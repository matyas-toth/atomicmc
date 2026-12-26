//! Clouds that potions and dragons leave (`AreaEffectCloud`), what a potion holds, and effects
//! that do something of their own when their bearer is hurt or dies.

use super::nbt::{Compound, Tag};
use crate::combat::{effect_flag, effect_id as E, ActiveEffect};
use crate::mob::Rng;
use crate::mob_ai::{GenericEntity, WorldMob};
use crate::tenant::{TenantInner, TenantRuntime};
use atomic_protocol::items::ItemStack;
use atomic_protocol::types::BlockPos;
use atomic_world::physics::Aabb;
use atomic_world::section::SectionInterner;
use atomic_world::Dimension;
use uuid::Uuid;

/// The effects a potion has besides those of its kind.
pub fn own_effects(contents: &Compound) -> Vec<ActiveEffect> {
    super::entity_state::read_effects(contents.get("custom_effects"))
}

/// `PotionContents.forEachEffect(..., scale)`
pub fn doses(contents: &Compound, scale: f32) -> Vec<ActiveEffect> {
    let mut out: Vec<ActiveEffect> = Vec::new();
    let name = contents.get("potion").and_then(Tag::as_str).unwrap_or("").trim_start_matches("minecraft:");
    if let Some(p) = atomic_data::POTIONS.iter().find(|p| p.name == name) {
        let l = &atomic_data::POTION_EFFECTS[p.effect_start as usize..p.effect_start as usize + p.effect_len as usize];
        out.extend(l.iter().map(|e| ActiveEffect { effect_id: e.effect_id, amplifier: e.amplifier, duration_ticks: e.duration_ticks as i32, flags: effect_flag::SHOWN }));
    }
    out.extend(own_effects(contents));
    if scale != 1.0 {
        // withScaledDuration
        out.iter_mut().filter(|d| d.duration_ticks != -1).for_each(|d| d.duration_ticks = ((d.duration_ticks as f32 * scale).floor() as i32).max(1));
    }
    out
}

/// Whether an effect does what it does at once.
pub fn at_once(id: u8) -> bool {
    matches!(id, E::INSTANT_HEALTH | E::INSTANT_DAMAGE)
}

/// `POTION_DURATION_SCALE` of an item, or `other`.
pub fn duration_scale(s: &ItemStack, other: f32) -> f32 {
    s.component("potion_duration_scale").and_then(|s| s.trim_end_matches('f').parse().ok()).unwrap_or(other)
}

/// `DataComponents.POTION_CONTENTS` of an item.
pub fn contents_of(s: &ItemStack) -> Compound {
    let c = super::entity_nbt::item_nbt(s);
    let parts = c.get("components").and_then(Tag::as_compound);
    match parts.and_then(|c| c.get("minecraft:potion_contents")) {
        Some(Tag::Compound(c)) => c.clone(),
        // The short form is the potion alone
        Some(t @ Tag::String(_)) => {
            let mut c = Compound::new();
            c.put("potion", t.clone());
            c
        }
        _ => Compound::new(),
    }
}

fn in_tag(kind: u16, t: &str) -> bool {
    atomic_data::entity_tag_id_by_name(t).is_some_and(|t| atomic_data::entity_has_tag(t, kind))
}

fn effect(name: &str) -> u8 {
    atomic_data::status_effect_by_name(name).map_or(u8::MAX, |d| d.id)
}

/// `LivingEntity.canBeAffected`
pub fn can_be_affected(m: &WorldMob, id: u8) -> bool {
    let name = m.def().name;
    if matches!(name, "wither" | "ender_dragon") || matches!(name, "spider" | "cave_spider") && id == E::POISON || name == "wither_skeleton" && id == E::WITHER {
        return false;
    }
    if in_tag(m.entity_type_id, "immune_to_infested") {
        id != effect("infested")
    } else if in_tag(m.entity_type_id, "immune_to_oozing") {
        id != effect("oozing")
    } else {
        !in_tag(m.entity_type_id, "ignores_poison_and_regen") || id != E::POISON && id != E::REGENERATION
    }
}

/// Effects that wait for their bearer to die, as bits.
pub fn last_wills(l: &crate::combat::ActiveEffects) -> u8 {
    ["wind_charged", "weaving", "oozing"].iter().enumerate().map(|(i, n)| (l.has(effect(n)) as u8) << i).sum()
}

impl TenantRuntime {
    /// A cloud with what is in it; `more` is the NBT it differs in from others.
    pub(crate) fn spread_cloud(&self, g: &mut TenantInner, dim: Dimension, at: [f64; 3], owner: Option<i32>, contents: Compound, more: &[(&str, Tag)]) -> i32 {
        let id = self.alloc_entity_id();
        let mut n = Compound::new();
        n.put("potion_contents", Tag::Compound(contents));
        for (k, v) in more {
            n.put(*k, v.clone());
        }
        let who = owner.and_then(|o| g.players.get(&o).map(|p| p.uuid).or_else(|| g.mobs.iter().find(|m| m.entity_id == o).map(|m| m.uuid)));
        if let Some(u) = who {
            n.put("Owner", super::entity_nbt::uuid_tag(u));
        }
        g.generic_entities.push(GenericEntity {
            entity_id: id,
            uuid: Uuid::new_v4(),
            entity_type_id: atomic_data::entity_id_by_name("area_effect_cloud").unwrap_or(0),
            dimension: dim,
            x: at[0],
            y: at[1],
            z: at[2],
            yaw: 0.0,
            pitch: 0.0,
            vel: [0.0; 3],
            age: 0,
            state: [0; 5],
            collided: false,
            nbt: Some(Box::new(n)),
        });
        id
    }

    /// The breath a dragon leaves where its fireball lands.
    pub(crate) fn spread_breath(&self, g: &mut TenantInner, dim: Dimension, at: [f64; 3], owner: Option<i32>, radius: f32, duration: i32, grows: f32) -> i32 {
        let mut e = Compound::new();
        e.put("id", Tag::String("minecraft:instant_damage".into()));
        e.put("duration", Tag::Int(1));
        e.put("amplifier", Tag::Byte(1));
        e.put("show_icon", Tag::Byte(1));
        let mut c = Compound::new();
        c.put("custom_effects", Tag::List(vec![Tag::Compound(e)]));
        let mut p = Compound::new();
        p.put("type", Tag::String("minecraft:dragon_breath".into()));
        let more = [
            ("custom_particle", Tag::Compound(p)),
            ("Radius", Tag::Float(radius)),
            ("Duration", Tag::Int(duration)),
            ("RadiusPerTick", Tag::Float(grows)),
            ("potion_duration_scale", Tag::Float(0.25)),
        ];
        self.spread_cloud(g, dim, at, owner, c, &more)
    }

    /// `AreaEffectCloud.serverTick`; false when it is gone.
    pub(super) fn tick_cloud(&self, g: &mut TenantInner, i: usize, interner: &SectionInterner) -> bool {
        let e = &mut g.generic_entities[i];
        let age = e.value("Age") as i32 + 1;
        e.nbt_mut().put("Age", Tag::Int(age));
        let (duration, wait) = (e.value("Duration") as i32, e.value("WaitTime") as i32);
        if duration != -1 && age - wait >= duration {
            return false;
        }
        if age < wait {
            return true;
        }
        let mut radius = e.value("Radius") as f32;
        let grows = e.value("RadiusPerTick") as f32;
        let mut set = |e: &mut GenericEntity, r: f32| {
            radius = r.clamp(0.0, 32.0);
            e.nbt_mut().put("Radius", Tag::Float(radius));
            r >= 0.5
        };
        if grows != 0.0 && !set(e, e.value("Radius") as f32 + grows) {
            return false;
        }
        let id = e.entity_id;
        if age % 5 != 0 {
            return true;
        }
        let scale = e.nbt.as_ref().and_then(|n| n.get("potion_duration_scale")).and_then(Tag::as_f64).unwrap_or(1.0) as f32;
        let contents = e.nbt.as_ref().and_then(|n| n.get("potion_contents")).and_then(Tag::as_compound).cloned().unwrap_or_default();
        let l = doses(&contents, scale);
        let mut victims = g.cloud_victims.remove(&id).unwrap_or_default();
        victims.retain(|v| age < v.1);
        if l.is_empty() {
            return true;
        }
        let e = &g.generic_entities[i];
        let (dim, at, again) = (e.dimension, [e.x, e.y, e.z], e.value("ReapplicationDelay") as i32);
        let (less, on_use) = (e.value("RadiusOnUse") as f32, e.value("DurationOnUse") as i32);
        let owner = e.nbt.as_ref().and_then(|n| super::entity_state::uuid_from(n.get("Owner")));
        let owner = owner.and_then(|u| {
            let p = g.players.values().find(|p| p.uuid == u).map(|p| p.entity_id);
            p.or_else(|| g.mobs.iter().find(|m| m.uuid == u).map(|m| m.entity_id))
        });
        let b = Aabb::of_entity(at[0], at[1], at[2], radius as f64 * 2.0, 0.5);
        let near = |x: f64, z: f64| (x - at[0]).powi(2) + (z - at[2]).powi(2) <= radius as f64 * radius as f64;
        let mut hit: Vec<i32> = g
            .players
            .values()
            .filter(|p| p.dimension == dim && !p.vitals.is_dead && p.gamemode != 3 && near(p.x, p.z) && super::player_move::bb(p).intersects(&b))
            .map(|p| p.entity_id)
            .collect();
        hit.extend(
            g.mobs
                .iter()
                .filter(|m| m.dimension == dim && m.health > 0.0 && !super::armor_stand::is_stand(m) && near(m.x, m.z))
                .filter(|m| crate::mob::mob_ent(m).bb().intersects(&b) && l.iter().any(|d| can_be_affected(m, d.effect_id)))
                .map(|m| m.entity_id),
        );
        let mut left = duration;
        let mut r = radius;
        for who in hit {
            if victims.iter().any(|v| v.0 == who) {
                continue;
            }
            victims.push((who, age + again));
            for d in &l {
                if at_once(d.effect_id) {
                    self.instant_effect(g, who, d.effect_id, d.amplifier, 0.5, owner, interner);
                } else {
                    self.give_effect(g, who, *d);
                }
            }
            let Some(e) = g.generic_entities.iter_mut().find(|e| e.entity_id == id) else { return true };
            if less != 0.0 {
                r += less;
                if r < 0.5 {
                    return false;
                }
                e.nbt_mut().put("Radius", Tag::Float(r));
            }
            if on_use != 0 && left != -1 {
                left += on_use;
                if left <= 0 {
                    return false;
                }
                e.nbt_mut().put("Duration", Tag::Int(left));
            }
        }
        if !victims.is_empty() {
            g.cloud_victims.insert(id, victims);
        }
        true
    }

    /// `MobEffect.onMobHurt`: silverfish come out of the infested.
    pub(crate) fn effects_when_hurt(&self, g: &mut TenantInner, id: i32) {
        let (infested, dim, at, h, yaw, pitch) = match g.players.get(&id) {
            Some(p) => (p.vitals.effects.has(effect("infested")), p.dimension, [p.x, p.y, p.z], 1.8, p.yaw, p.pitch),
            None => {
                let Some(m) = g.mobs.iter().find(|m| m.entity_id == id) else { return };
                let Some(x) = m.ext.as_ref().filter(|x| !x.effects.list.is_empty()) else { return };
                let pitch = m.ai.as_ref().map_or(0.0, |a| a.pitch);
                (x.effects.has(effect("infested")), m.dimension, [m.x, m.y, m.z], crate::mob::dims(m).1, m.yaw, pitch)
            }
        };
        if !infested {
            return;
        }
        let mut r = Rng(g.world_for_mut(dim).rand_u64());
        if r.f32() > 0.1 {
            return;
        }
        for _ in 0..1 + r.int(2) {
            let (y, x) = (yaw.to_radians(), pitch.to_radians());
            let v = [-y.sin() * x.cos() * 0.3, -x.sin() * 0.45, y.cos() * x.cos() * 0.3];
            let a = (r.f32() - 0.5) * std::f32::consts::PI;
            let v = [v[0] * a.cos() + v[2] * a.sin(), v[1], v[2] * a.cos() - v[0] * a.sin()];
            let Some(kind) = atomic_data::entity_id_by_name("silverfish") else { return };
            let mut m = WorldMob::new(self.alloc_entity_id(), Uuid::new_v4(), kind, dim, at[0], at[1] + h / 2.0, at[2]);
            (m.vx, m.vy, m.vz) = (v[0] as f64, v[1] as f64, v[2] as f64);
            m.yaw = r.f32() * 360.0;
            let p = (m.x, m.y, m.z);
            self.add_mob(g, m);
            g.play_sound(dim, p, "entity.silverfish.hurt", 5, 1.0, 1.0, None, self.compression());
        }
    }

    /// `MobEffect.onMobRemoved` of someone who was killed; `wills` as in [`last_wills`].
    pub(crate) fn effects_when_gone(&self, g: &mut TenantInner, dim: Dimension, at: [f64; 3], size: (f64, f64), wills: u8, player: bool) {
        let mut r = Rng(g.world_for_mut(dim).rand_u64());
        let interner = self.interner.clone();
        if wills & 1 != 0 {
            let radius = 3.0 + r.f32() * 2.0;
            let b = super::blast::Blast { breeze: true, ..super::blast::Blast::new(radius, super::blast::Interaction::Trigger) };
            self.explode(g, dim, (at[0], at[1] + size.1 / 2.0, at[2]), b, &interner);
        }
        if wills & 2 != 0 && (player || g.gamerules.get_bool(super::gamerules::rule::MOB_GRIEFING)) {
            let p = BlockPos::new(at[0].floor() as i32, at[1].floor() as i32, at[2].floor() as i32);
            let most = 2 + r.int(2) as usize;
            let mut set: Vec<BlockPos> = Vec::new();
            for _ in 0..15 {
                let q = BlockPos::new(p.x + r.int(3) - 1, p.y + r.int(3) - 1, p.z + r.int(3) - 1);
                let w = g.world_for_mut(dim);
                let below = w.get_block(BlockPos::new(q.x, q.y - 1, q.z));
                if set.contains(&q) || !atomic_data::state_bits::replaceable(w.get_block(q)) || !atomic_data::state_props::face_sturdy(below, 1) {
                    continue;
                }
                set.push(q);
                if set.len() >= most {
                    break;
                }
            }
            let web = atomic_data::default_state_by_name("cobweb").unwrap_or(0);
            for q in set {
                self.set_state(g, dim, &interner, q, web, 3);
                g.level_event(dim, 3018, q, 0, false, self.compression());
            }
        }
        if wills & 4 != 0 {
            let most = g.gamerules.get_int(super::gamerules::rule::MAX_ENTITY_CRAMMING);
            let b = Aabb::of_entity(at[0], at[1], at[2], size.0, size.1).inflate(2.0);
            let near = g.mobs.iter().filter(|m| m.dimension == dim && m.def().name == "slime" && crate::mob::mob_ent(m).bb().intersects(&b)).count() as i32;
            // Mth.clamp(0, room, 2)
            let n = if most < 1 { 2 } else if most - near > 0 { (most - near).min(2) } else { 0 };
            let Some(kind) = atomic_data::entity_id_by_name("slime") else { return };
            for _ in 0..n {
                let mut m = WorldMob::new_slime_child(self.alloc_entity_id(), Uuid::new_v4(), kind, dim, at[0], at[1] + 0.5, at[2], 2);
                m.yaw = r.f32() * 360.0;
                self.add_mob(g, m);
            }
        }
    }
}

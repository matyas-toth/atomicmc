//! Damage, death and despawning of mobs.

use atomic_world::sculk::Event;
use crate::vanilla::player_hurt::Blame;
use super::{index_of, Cx, Rng};
use crate::combat::effect_id;
use crate::mob_ai::{MobExtra, WorldMob};
use crate::tenant::{TenantInner, TenantRuntime};
use crate::vanilla::armor_stand;
use crate::vanilla::attributes::{self as at, attr};
use crate::vanilla::cmd_misc::{mob_knockback, mob_on_ground, MobHurt};
use crate::vanilla::damage_data::tag;
use crate::vanilla::gamerules::rule;
use crate::vanilla::living::{damage_after_armor, damage_tags};
use atomic_data::{entity_flags, MobCategory};
use atomic_protocol::ids::play_cb;
use atomic_protocol::items::ItemStack;
use atomic_protocol::packets::*;
use atomic_protocol::types::{build_packet, BlockPos};
use atomic_world::physics::Aabb;
use atomic_world::section::SectionInterner;
use atomic_world::{blocks, Dimension};
use uuid::Uuid;

/// A mob playing its death animation (`deathTime`).
#[derive(Debug, Clone, Copy)]
pub struct Dying {
    pub id: i32,
    pub kind: u16,
    pub dim: Dimension,
    pub until: u64,
    /// It is still there for whoever wants its place.
    pub at: [f64; 3],
    pub size: (f64, f64),
    /// Effects that still do something at the end.
    pub wills: u8,
}

/// Marks a creaking that comes apart (`tearDown`) among the wills.
pub const CRUMBLES: u8 = 128;

/// `Mob.removeWhenFarAway`
fn removed_when_far(m: &WorldMob) -> bool {
    let named = m.custom_name().is_some();
    match m.def().name {
        "cod" | "pufferfish" | "salmon" | "tadpole" | "tropical_fish" | "axolotl" => !named,
        "cat" | "ocelot" => !matches!(m.extra, MobExtra::Tamed { .. }) && m.ai.as_ref().is_some_and(|a| a.tick_count > 2400),
        "chicken" | "iron_golem" | "shulker" | "snow_golem" | "allay" | "villager" | "wandering_trader" | "warden" | "ender_dragon"
        | "zoglin" | "wither" => false,
        "strider" | "armor_stand" => false,
        "hoglin" | "piglin" => true,
        _ => m.def().category as u8 != MobCategory::Creature as u8,
    }
}

/// `Mob.shouldDespawnInPeaceful`
fn hates_peace(name: &str, m: &WorldMob) -> bool {
    matches!(m.def().category, MobCategory::Monster) && !matches!(name, "piglin" | "shulker" | "ender_dragon")
}

/// `Mob.wantsToPickUp`
pub fn wants(m: &WorldMob, s: &ItemStack) -> bool {
    match m.def().name {
        "villager" => super::villagers::wants(m, s),
        "allay" => super::beasts::wants_item(m, s),
        "piglin" => super::piglins::wants_item(m, s),
        "fox" | "dolphin" | "panda" => false,
        _ => m.picks_up() && super::gear::wants(m, s),
    }
}

/// `Mob.aiStep`: take what lies around.
pub fn pick_up(c: &mut super::Cx) {
    let name = c.name();
    let allay = name == "allay";
    if c.g.dropped_items.is_empty() || !allay && !c.m().picks_up() {
        return;
    }
    let may = if allay { super::beasts::may_pick_up(c.m()) } else { c.m().picks_up() };
    if !may || !c.mob_griefing() {
        return;
    }
    let b = c.bb();
    let up = if allay { 1.0 } else { 0.0 };
    let b = Aabb { min: [b.min[0] - 1.0, b.min[1] - up, b.min[2] - 1.0], max: [b.max[0] + 1.0, b.max[1] + up, b.max[2] + 1.0] };
    let mut k = 0;
    while k < c.g.dropped_items.len() {
        let i = &c.g.dropped_items[k];
        let close = i.dimension == c.dim && i.pickup_delay == 0 && Aabb::of_entity(i.x, i.y, i.z, 0.25, 0.25).intersects(&b);
        if !close || !wants(c.m(), &i.item) {
            k += 1;
            continue;
        }
        let (id, item) = (i.entity_id, i.item);
        let left = match name {
            "allay" => super::beasts::take_in(c.mm(), item),
            "villager" => c.vm().add_item(item),
            _ => {
                let n = if name == "piglin" { super::piglins::pick_up(c, item) } else { super::gear::equip(c, item).count };
                if n == 0 {
                    k += 1;
                    continue;
                }
                // Something may have been put down in its place.
                k = match c.g.dropped_items.iter().position(|i| i.entity_id == id) {
                    Some(k) => k,
                    None => break,
                };
                if n == item.count { ItemStack::EMPTY } else { ItemStack { count: item.count - n, ..item } }
            }
        };
        let n = item.count - left.count;
        let p = encode_take_item_entity(id, c.id, n as i32, c.rt.compression());
        c.g.to_watchers(id, p);
        if left.is_empty() {
            c.g.dropped_items.remove(k);
        } else {
            c.g.dropped_items[k].item = left;
            k += 1;
        }
    }
}

/// `getExperienceReward` of what has died, 0 when it drops none.
fn experience(dead: &WorldMob, r: &mut Rng) -> i32 {
    let name = dead.def().name;
    let hostile = matches!(dead.def().category, MobCategory::Monster);
    if dead.is_baby && !hostile || armor_stand::is_stand(dead) {
        return 0;
    }
    let mut xp = match (&dead.extra, dead.def().category) {
        (MobExtra::Slime { size }, _) => *size as i32,
        (_, MobCategory::Creature | MobCategory::WaterCreature | MobCategory::WaterAmbient | MobCategory::Axolotls | MobCategory::UndergroundWater)
            if !matches!(name, "wandering_trader") =>
        {
            1 + r.int(3)
        }
        _ => dead.def().xp_reward as i32,
    };
    if dead.is_baby && matches!(name, "zombie" | "husk" | "drowned" | "zombie_villager" | "zombified_piglin") {
        xp = (xp as f64 * 2.5) as i32;
    }
    if xp > 0 {
        xp += dead.equipment.iter().flat_map(|e| e.iter()).filter(|i| !i.is_empty()).map(|_| 1 + r.int(3)).sum::<i32>();
    }
    xp
}

impl TenantRuntime {
    /// `Mob.checkDespawn`; true when the mob is gone.
    pub(super) fn check_despawn(&self, g: &mut TenantInner, i: usize, players: &[(Dimension, f64, f64, f64)], now: u64) -> bool {
        let m = &g.mobs[i];
        let gone = if g.settings.difficulty == 0 && hates_peace(m.def().name, m) {
            true
        } else if m.ext.as_ref().is_some_and(|e| e.persistence_required) || m.carried != 0 {
            g.mobs[i].no_action = 0;
            false
        } else {
            let d2 = players
                .iter()
                .filter(|p| p.0 == m.dimension)
                .map(|p| (p.1 - m.x).powi(2) + (p.2 - m.y).powi(2) + (p.3 - m.z).powi(2))
                .fold(f64::INFINITY, f64::min);
            let hard = if m.def().category as u8 == MobCategory::WaterAmbient as u8 { 64.0 } else { 128.0 };
            if d2 == f64::INFINITY {
                false
            } else if d2 > 32.0 * 32.0 {
                let r = |n: i32| Rng(now ^ (m.entity_id as u64) << 32).int(n);
                (d2 > hard * hard || m.no_action > 600 && r(800) == 0) && removed_when_far(m) && !super::wanderers::stays(m, d2)
            } else {
                g.mobs[i].no_action = 0;
                false
            }
        };
        if gone {
            g.mobs.remove(i);
        }
        gone
    }

    /// `LivingEntity.hurtServer` on `g.mobs[idx]` (the caller handles death): i-frames, armor, the
    /// damage event and the knockback on a fresh hit.
    pub(crate) fn hurt_mob_at(&self, g: &mut TenantInner, idx: usize, amount: f32, dtype: i32, from: &Blame) -> MobHurt {
        let attacker = from.by;
        let none = MobHurt::default();
        let tags = damage_tags(dtype);
        if armor_stand::is_stand(&g.mobs[idx]) {
            return self.hurt_stand(g, idx, tags, attacker);
        }
        let is = |t: u64| tags & t != 0;
        if g.mobs[idx].def().name == "warden" {
            if super::warden::underground(&g.mobs[idx]) && !is(tag::BYPASSES_INVULNERABILITY) {
                return none;
            }
            super::warden::hurt(self, g, idx, from);
        }
        if let Some(hurt) = self.sway(g, idx, tags, from) {
            return MobHurt { hurt, ..none };
        }
        let on_ground = mob_on_ground(g, idx);
        let now = g.meta.world_age.max(0) as u64;
        let is_breeze = |i: usize| g.mobs[i].def().name == "breeze";
        let breach = crate::vanilla::enchants::breach(&crate::vanilla::enchants::weapon_of(g, from));
        let own_kind = is_breeze(idx) && attacker.and_then(|a| super::index_of(g, a)).is_some_and(is_breeze);
        let m = &mut g.mobs[idx];
        let bypass_invul = is(tag::BYPASSES_INVULNERABILITY);
        let ext = m.ext.as_deref();
        if m.health <= 0.0 || ext.is_some_and(|x| x.invulnerable) && !bypass_invul {
            return none;
        }
        let name = m.def().name;
        if is(tag::IS_FIRE) && (m.def().flags & entity_flags::FIRE_IMMUNE != 0 || ext.is_some_and(|e| e.effects.has(effect_id::FIRE_RESISTANCE)))
            || is(tag::IS_FALL) && atomic_data::entity_tag_id_by_name("fall_damage_immune").is_some_and(|t| atomic_data::entity_has_tag(t, m.entity_type_id))
            || is(tag::WITHER_IMMUNE_TO) && name == "wither"
            || own_kind
            || m.equipment.as_ref().is_some_and(|e| crate::vanilla::enchants::immune(&e[2], tags))
        {
            return none;
        }
        if m.sleeping().is_some() {
            self.mob_wakes(g, idx);
        }
        let Some(amount) = self.before_hurt(g, idx, amount, dtype, from) else { return none };
        if name == "axolotl" {
            let mut r = Rng(now ^ (g.mobs[idx].entity_id as u64) << 32 ^ g.world_for_mut(Dimension::Overworld).rand_u64());
            super::beasts::may_play_dead(&mut g.mobs[idx], amount, from.by.is_some() || from.direct.is_some(), &mut r);
        }
        let m = &mut g.mobs[idx];
        let ext = m.ext.as_deref();
        m.no_action = 0;
        let mut amount = amount.max(0.0);
        if is(tag::IS_FREEZING)
            && atomic_data::entity_tag_id_by_name("freeze_hurts_extra_types").is_some_and(|t| atomic_data::entity_has_tag(t, m.entity_type_id))
        {
            amount *= 5.0;
        }
        let mut dealt = amount;
        let last = ext.map_or(0.0, |x| x.last_hurt);
        let fresh = m.invulnerable_ticks <= 10;
        if !fresh {
            if amount <= last {
                return none;
            }
            dealt = amount - last;
        }
        // A helmet takes a quarter of what falls on it.
        if is(tag::DAMAGES_HELMET) && m.equipment.as_ref().is_some_and(|e| !e[5].is_empty()) {
            dealt *= 0.75;
            amount *= 0.75;
        }
        // getDamageAfterArmorAbsorb
        if !is(tag::BYPASSES_ARMOR) {
            let own = crate::vanilla::equipment::mob_attributes(m);
            let value = |a: u8| at::compute_value(at::AttrHolder::Mob(m.entity_type_id), a, at::get(&own, a)) as f32;
            let (armor, tough) = (value(attr::ARMOR), value(attr::ARMOR_TOUGHNESS));
            dealt = damage_after_armor(dealt, armor.floor(), tough, breach);
        }
        // getDamageAfterMagicAbsorb
        if !is(tag::BYPASSES_EFFECTS) {
            let res = m.ext.as_ref().map_or(0, |e| e.effects.level(effect_id::RESISTANCE)) as i32;
            if res > 0 && !is(tag::BYPASSES_RESISTANCE) {
                dealt = (dealt * (25 - res * 5) as f32 / 25.0).max(0.0);
            }
            if dealt > 0.0 && !is(tag::BYPASSES_ENCHANTMENTS) {
                if let Some(e) = &m.equipment {
                    let flags = atomic_data::damage_type_def(dtype).map_or(0, |d| d.tag_mask);
                    dealt *= crate::combat::armor_enchant_mitigation(&[e[5], e[4], e[3], e[2]], flags);
                }
            }
            if name == "witch" {
                if attacker == Some(m.entity_id) {
                    dealt = 0.0;
                } else if is(tag::WITCH_RESISTANT_TO) {
                    dealt *= 0.15;
                }
            }
        }
        // Absorption
        let gold = m.keep.as_ref().and_then(|k| k.nbt.as_ref()).and_then(|n| n.get("AbsorptionAmount")).and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
        if gold > 0.0 {
            let taken = gold.min(dealt);
            dealt -= taken;
            let left = crate::vanilla::nbt::Tag::Float(gold - taken);
            m.keep_mut().nbt.get_or_insert_with(Default::default).put("AbsorptionAmount", left);
        }
        let armored = super::hurt::armor_absorbs(m, tags);
        let before = m.health;
        let x = m.ext_mut();
        x.last_hurt = amount;
        // Its maximum is looked at from now on.
        crate::vanilla::attributes::get_mut(&mut x.attributes, attr::MAX_HEALTH);
        if !armored {
            m.health -= dealt;
        }
        if fresh {
            m.invulnerable_ticks = 20;
        }
        let eid = m.entity_id;
        m.last_damage = Some((dtype, now));
        // resolveMobResponsibleForDamage, resolvePlayerResponsibleForDamage
        if let Some(a) = attacker {
            if !is(tag::NO_ANGER) && !(name == "warden" && dtype == crate::vanilla::living::damage_id("sonic_boom")) {
                m.last_hurt_by = Some((a, now));
                if name == "villager" {
                    self.villager_hurt(g, idx, a);
                }
            }
            let owner = match index_of(g, a).map(|i| g.mobs[i].extra) {
                Some(MobExtra::Tamed { owner_eid }) => owner_eid,
                _ => a,
            };
            if g.players.contains_key(&owner) {
                g.mobs[idx].hurt_by_player = Some((owner, now));
            }
        }
        if armored {
            self.wear_wolf_armor(g, idx, dealt);
        }
        let m = &mut g.mobs[idx];
        if fresh {
            if !is(tag::NO_KNOCKBACK) && name != "shulker" {
                let d = from.from(m.x, m.z);
                let mut r = Rng(now ^ (eid as u64) << 24);
                mob_knockback(m, on_ground, 0.4, d, || r.f64());
            }
            super::special::on_hurt(m, attacker.is_some());
            g.to_watchers(eid, encode_damage_event(eid, dtype, attacker, from.direct, self.compression()));
        }
        let m = &mut g.mobs[idx];
        let died = m.health <= 0.0;
        if dealt > 0.0 || gold > 0.0 {
            g.entity_event(Event::EntityDamage, eid, eid);
        }
        // Goals of others react to who hit whom.
        if let Some(a) = attacker {
            if let Some(p) = g.players.get_mut(&a) {
                p.last_hurt_mob = Some((eid, now));
            }
        }
        if let Some(a) = attacker.filter(|a| g.players.contains_key(a)) {
            let e = crate::vanilla::advancements::mob_subject(&g.mobs[idx]);
            self.criterion_blow(g, a, "player_hurt_entity", &e, dtype, dealt);
        }
        if fresh && !died {
            // Mob.playHurtSound
            let m = &mut g.mobs[idx];
            let d = m.def();
            if let Some(a) = m.ai.as_mut() {
                a.ambient_time = -super::sounds::interval(d.name, d.category);
            }
            if armored {
                let at = &g.mobs[idx];
                g.play_sound(at.dimension, (at.x, at.y, at.z), "item.wolf_armor.damage", 6, 0.4, 1.0, None, self.compression());
            } else {
                self.mob_sound(g, &g.mobs[idx], super::sounds::Kind::Hurt);
            }
            // playSecondaryHurtSound
            if dtype == crate::vanilla::living::damage_id("thorns") {
                let at = &g.mobs[idx];
                g.play_sound(at.dimension, (at.x, at.y, at.z), "enchant.thorns.hit", 5, 1.0, 1.0, None, self.compression());
            }
        }
        if !died {
            self.after_hurt(g, idx, before, from);
            self.effects_when_hurt(g, eid);
        }
        MobHurt { hurt: true, fresh, died, marked: fresh && !is(tag::NO_IMPACT) }
    }

    /// `LivingEntity.die`: drops, experience, splitting and the death animation.
    pub(crate) fn kill_mob_locked(
        &self,
        g: &mut TenantInner,
        idx: usize,
        attacker: Option<i32>,
        seed: u64,
        interner: &SectionInterner,
    ) {
        let comp = self.compression();
        let now = g.meta.world_age.max(0) as u64;
        let loot = g.gamerules.get_bool(rule::DO_MOB_LOOT);
        let owner = g.mobs[idx].owner_uuid.and_then(|u| g.players.values().find(|p| p.uuid == u)).map(|p| p.entity_id);
        if let Some(o) = owner.filter(|_| g.gamerules.get_bool(rule::SHOW_DEATH_MESSAGES)) {
            // TamableAnimal.die
            let msg = crate::vanilla::death::pet_message(g, &g.mobs[idx], attacker);
            let _ = g.players[&o].tx.try_send(encode_system_chat_text(&msg, false, comp));
        }
        if g.mobs[idx].sleeping().is_some() {
            self.mob_wakes(g, idx);
        }
        let mut dead = g.mobs.remove(idx);
        if super::raids::is_raider(dead.def().name) {
            self.raider_died(g, &dead, attacker);
        }
        if dead.keep.as_ref().is_some_and(|k| k.brain.is_some()) {
            super::villagers::died(g, &dead, attacker);
        }
        let mut r = Rng(seed ^ 0x5DEE_CE66);
        let xp = experience(&dead, &mut r);
        let taken = self.died_near(g, dead.entity_id, dead.dimension, [dead.x, dead.y, dead.z], xp);
        let credit = attacker.filter(|a| g.players.contains_key(a)).or_else(|| {
            dead.hurt_by_player.filter(|(p, t)| now.saturating_sub(*t) < 100 && g.players.contains_key(p)).map(|(p, _)| p)
        });
        if let Some(p) = credit.filter(|_| !armor_stand::is_stand(&dead)) {
            self.award_kill(g, p, None);
            if attacker == Some(p) {
                self.award_stat(g, p, crate::vanilla::stats::KILLED, dead.entity_type_id, 1);
            }
            let e = crate::vanilla::advancements::mob_subject(&dead);
            self.criterion_blow(g, p, "player_killed_entity", &e, dead.last_damage.map_or(18, |d| d.0), 0.0);
        }
        let (dim, id, name) = (dead.dimension, dead.entity_id, dead.def().name);
        g.survival_dirty = true;
        if armor_stand::is_stand(&dead) {
            self.drop_stand(g, &dead);
            return;
        }

        let by_player = attacker.is_some_and(|a| g.players.contains_key(&a)) || dead.hurt_by_player.is_some_and(|(_, t)| now.saturating_sub(t) < 100);
        let at = [dead.x, dead.y, dead.z];
        if name == "ender_dragon" {
            self.dragon_died(g, dim, attacker, interner);
        } else if name == "wither" {
            if let Some(star) = atomic_data::item_id_by_name("nether_star") {
                self.spawn_dropped_item_locked(g, dim, ItemStack::new(star as i32, 1), at[0], at[1], at[2]);
            }
        }
        // The last blow made its maximum worth knowing.
        if dead.ai.as_ref().is_some_and(|a| crate::vanilla::attributes::get(&a.sent_attributes, attr::MAX_HEALTH).is_none()) {
            use crate::vanilla::attributes as at;
            let mut l = crate::vanilla::equipment::mob_attributes(&dead);
            at::get_mut(&mut l, attr::MAX_HEALTH);
            l.retain(|o| o.attr == attr::MAX_HEALTH);
            g.to_watchers(id, at::encode_attributes(id, at::AttrHolder::Mob(dead.entity_type_id), &l, comp));
        }
        let hostile = matches!(dead.def().category, MobCategory::Monster);
        if loot && (!dead.is_baby || hostile) {
            for d in self.mob_loot(g, &dead, attacker, by_player, dead.last_damage.map_or(18, |d| d.0)) {
                self.spawn_dropped_item_locked(g, dim, d, at[0], at[1], at[2]);
            }
        }
        if name == "allay" {
            // Allay.dropEquipment
            for i in [super::beasts::empty_bag(&mut dead), dead.worn(0)] {
                if loot && !i.is_empty() {
                    self.spawn_dropped_item_locked(g, dim, i, at[0], at[1], at[2]);
                }
            }
        }
        // Mob.dropCustomDeathLoot: worn and held items with their 8.5% chance
        if loot {
            let looting = attacker.and_then(|a| g.players.get(&a)).map_or(0, |p| p.inventory.hotbar_slot(p.held_slot).enchant_level_by_name("looting"));
            for (k, i) in dead.equipment.iter().flat_map(|e| e.iter()).enumerate().filter(|(k, i)| !i.is_empty() && (name != "allay" || *k != 0)) {
                let chance = dead.drop_chance(k);
                let sure = chance > 1.0;
                if (by_player || sure) && r.f32() < if sure { chance } else { chance + looting as f32 * 0.01 } {
                    let mut i = *i;
                    if !sure && i.max_damage() > 0 {
                        let max = i.max_damage() as i32;
                        i.damage = (max - r.int(1 + r.clone().int((max - 3).max(1)))).max(0) as u16;
                    }
                    self.spawn_dropped_item_locked(g, dim, i, at[0], at[1], at[2]);
                }
            }
            if dead.carried != 0 {
                let item = atomic_data::block_def_for_state(dead.carried).item_id;
                self.spawn_dropped_item_locked(g, dim, ItemStack::new(item as i32, 1), at[0], at[1], at[2]);
            }
            // AbstractHorse.dropEquipment
            for i in dead.keep.iter().flat_map(|k| k.items.iter()) {
                if !i.is_empty() {
                    self.spawn_dropped_item_locked(g, dim, *i, at[0], at[1], at[2]);
                }
            }
            if dead.keep.as_ref().is_some_and(|k| k.chest) {
                if let Some(c) = atomic_data::item_id_by_name("chest") {
                    self.spawn_dropped_item_locked(g, dim, ItemStack::new(c as i32, 1), at[0], at[1], at[2]);
                }
            }
        }
        if by_player && loot && !taken && xp > 0 {
            self.award_xp_locked(g, dim, (at[0], at[1], at[2]), xp);
        }
        // Slime.remove: two to four halves
        if let MobExtra::Slime { size } = dead.extra {
            if size > 1 {
                let half = size as f64 / 2.0;
                let w = 0.52 * size as f64 / 2.0;
                for l in 0..2 + r.int(3) {
                    let (dx, dz) = (((l % 2) as f64 - 0.5) * w, ((l / 2) as f64 - 0.5) * w);
                    let mut c = WorldMob::new_slime_child(
                        self.alloc_entity_id(),
                        Uuid::new_v4(),
                        dead.entity_type_id,
                        dim,
                        at[0] + dx,
                        at[1] + 0.5,
                        at[2] + dz,
                        half as u8,
                    );
                    c.yaw = r.f32() * 360.0;
                    if let Some(e) = &dead.ext {
                        let x = c.ext_mut();
                        x.no_ai = e.no_ai;
                        x.custom_name = e.custom_name.clone();
                        x.invulnerable = e.invulnerable;
                        x.persistence_required = e.persistence_required;
                    }
                    self.add_mob(g, c);
                }
            }
        }
        self.mob_sound(g, &dead, super::sounds::Kind::Death);
        g.to_watchers(id, encode_entity_event(id, 3, comp));
        let news: Vec<_> = super::meta::unsent(&dead).into_iter().filter(|e| e.0 != 6 && e.0 != 9).collect();
        if !news.is_empty() {
            g.to_watchers(id, super::meta::data_packet(id, &news, &dead, comp));
        }
        let v = [dead.vx, dead.vy, dead.vz];
        if dead.ai.as_ref().is_some_and(|a| a.sent.vel != v) {
            g.to_watchers(id, encode_set_entity_motion(id, v[0], v[1], v[2], comp));
        }
        if dead.last_damage.is_some_and(|d| damage_tags(d.0) & tag::NO_IMPACT == 0) {
            // hurtMarked
            g.to_watchers(id, encode_set_entity_motion(id, v[0], v[1], v[2], comp));
        }
        g.to_watchers(
            id,
            build_packet(play_cb::SET_ENTITY_DATA, comp, |w| {
                w.write_varint(id);
                w.write_u8(6);
                w.write_varint(21);
                w.write_varint(7);
                w.write_u8(9);
                w.write_varint(3);
                w.write_f32(0.0);
                w.write_u8(0xFF);
            }),
        );
        let (w, h, _) = super::dims(&dead);
        let wills = dead.ext.as_ref().map_or(0, |e| crate::vanilla::clouds::last_wills(&e.effects));
        g.dying.push(Dying { id, kind: dead.entity_type_id, dim, until: now + 20, at, size: (w, h), wills });
    }

    fn dragon_died(&self, g: &mut TenantInner, dim: Dimension, attacker: Option<i32>, interner: &SectionInterner) {
        let comp = self.compression();
        let mut put = |p: BlockPos, st: u16| {
            let _ = g.world_for_mut(dim).set_block_raw(p, st, interner);
            g.block_changed(dim, p);
        };
        if let Some(egg) = atomic_data::default_state_by_name("dragon_egg") {
            put(BlockPos::new(0, 68, 0), egg);
        }
        for dx in -1..=1 {
            for dz in -1..=1 {
                if dx != 0 || dz != 0 {
                    put(BlockPos::new(dx, 64, dz), blocks::END_PORTAL);
                }
            }
        }
        if let Some(p) = attacker.and_then(|a| g.players.get_mut(&a)) {
            p.vitals.add_xp(12_000);
            let _ = p.tx.try_send(encode_set_experience(p.vitals.xp_progress, p.vitals.xp_level, p.vitals.xp_total, comp));
        }
    }

    /// `LivingEntity.tickDeath`: dead mobs vanish in a puff after a second.
    pub(super) fn tick_dying(&self, g: &mut TenantInner, now: u64) {
        if g.dying.is_empty() {
            return;
        }
        let comp = self.compression();
        let done: Vec<Dying> = g.dying.iter().filter(|d| d.until <= now).copied().collect();
        g.dying.retain(|d| d.until > now);
        for d in done {
            if d.wills & CRUMBLES != 0 {
                self.crumble(g, d.dim, [d.at[0], d.at[1] + d.size.1 / 2.0, d.at[2]], (d.size.0, d.size.1, 0.0));
                g.play_sound(d.dim, (d.at[0], d.at[1], d.at[2]), "entity.creaking.death", 5, 1.0, 1.0, None, comp);
                continue;
            }
            g.to_watchers(d.id, encode_entity_event(d.id, 60, comp));
            if d.wills != 0 {
                self.effects_when_gone(g, d.dim, d.at, d.size, d.wills, false);
            }
        }
    }

    /// The ender dragon: circles the fountain, strafes and perches.
    pub(super) fn tick_dragon(&self, g: &mut TenantInner, i: usize, now: u64) {
        let comp = self.compression();
        let m = &mut g.mobs[i];
        let (id, dim) = (m.entity_id, m.dimension);
        let MobExtra::Dragon { phase, phase_ticks } = &mut m.extra else { return };
        *phase_ticks = phase_ticks.saturating_sub(1);
        if *phase_ticks == 0 {
            *phase = (*phase + 1) % 3;
            *phase_ticks = [160, 100, 120][*phase as usize];
        }
        let (phase, left) = (*phase, *phase_ticks);
        let to = match phase {
            2 => [0.5, 66.0, 0.5],
            _ => {
                let a = (now as f64 * 0.02) % std::f64::consts::TAU;
                [a.cos() * 28.0, 76.0, a.sin() * 28.0]
            }
        };
        let near: Option<(i32, [f64; 3])> = g
            .players
            .values()
            .filter(|p| p.dimension == dim && p.gamemode != 1 && p.gamemode != 3 && !p.vitals.is_dead)
            .map(|p| (p.entity_id, [p.x, p.y, p.z]))
            .min_by(|a, b| {
                let d = |p: &[f64; 3]| p[0] * p[0] + p[2] * p[2];
                d(&a.1).total_cmp(&d(&b.1))
            });
        let m = &mut g.mobs[i];
        let step = |to: f64, at: f64, max: f64| ((to - at) * 0.04).clamp(-max, max);
        (m.vx, m.vy, m.vz) = (step(to[0], m.x, 0.3), step(to[1], m.y, 0.15), step(to[2], m.z, 0.3));
        m.x += m.vx;
        m.y += m.vy;
        m.z += m.vz;
        if m.vx.abs() + m.vz.abs() > 1.0e-4 {
            m.yaw = super::yaw_to(m.vx, m.vz) + 180.0;
        }
        let (x, y, z, yaw) = (m.x, m.y, m.z, m.yaw);
        if now % 3 == 0 {
            g.to_watchers(id, encode_teleport_entity(id, x, y, z, yaw, 0.0, false, comp));
        }
        let Some((pid, p)) = near else { return };
        let d2 = (p[0] - x).powi(2) + (p[1] - y).powi(2) + (p[2] - z).powi(2);
        if phase == 2 && x * x + z * z < 16.0 && left % 40 == 0 {
            self.spread_breath(g, dim, p, Some(id), 5.0, 200, 0.0);
        } else if d2 < 16.0 && now % 10 == 0 {
            self.damage_player_locked(g, pid, 10.0, crate::vanilla::living::damage_id("mob_attack"), Some(id));
        }
    }
}

/// `Mob.isSunBurnTick` and what zombies, skeletons and phantoms do about it.
pub(super) fn sun_burn(c: &mut Cx) {
    if c.dim != Dimension::Overworld || c.m().def().flags & entity_flags::BURNS_IN_DAYLIGHT == 0 {
        return;
    }
    if !c.bright_outside() {
        return;
    }
    let p = c.pos();
    let eye = BlockPos::new(p[0].floor() as i32, c.eye_y().floor() as i32, p[2].floor() as i32);
    // light_cost is the light dependent magic value minus a half
    let f = c.light_cost(eye) + 0.5;
    if f <= 0.5 || c.rng().f32() * 30.0 >= (f - 0.4) * 2.0 {
        return;
    }
    let a = c.ai();
    if a.in_water || a.in_powder_snow || a.was_in_powder_snow || c.in_rain() || !c.sky(eye) {
        return;
    }
    let wear = c.rng().int(2) as u16;
    let id = c.id;
    let m = c.mm();
    if let Some(h) = m.equipment.as_mut().map(|e| &mut e[5]).filter(|h| !h.is_empty()) {
        if h.max_damage() > 0 {
            h.damage += wear;
            if h.damage as u32 >= h.max_damage() as u32 {
                *h = ItemStack::EMPTY;
                c.event(49);
                let p = super::meta::encode_equipment(id, &[(5, ItemStack::EMPTY)], c.rt.compression());
                c.g.to_watchers(id, p);
            }
        }
        return;
    }
    super::set_alight(m, 160);
}

/// Fire part of `Entity.baseTick`; false when it killed the mob.
pub(super) fn burn(c: &mut Cx) -> bool {
    if c.m().fire_ticks == 0 {
        return true;
    }
    if c.ai().in_water || c.ai().in_powder_snow {
        c.mm().fire_ticks = 0;
        return true;
    }
    if c.m().def().flags & entity_flags::FIRE_IMMUNE != 0 {
        let m = c.mm();
        m.fire_ticks = m.fire_ticks.saturating_sub(4);
        return true;
    }
    if c.m().fire_ticks % 20 == 0 && !c.ai().in_lava && !c.hurt_me(1.0, "on_fire") {
        return false;
    }
    let m = c.mm();
    m.fire_ticks = m.fire_ticks.saturating_sub(1);
    true
}

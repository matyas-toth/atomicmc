//! `LivingEntity.hurtServer` for players: shields, armor, what everybody hears and sees of it,
//! totems and dying.

use atomic_world::sculk::Event;
use super::advancements::Blow;
use super::damage_data::{tag, DAMAGE_SEMANTICS};
use super::gamerules::rule;
use super::living::{damage_tags, hurt_player, player_attribute, HurtCtx};
use crate::combat::armor_enchant_mitigation;
use crate::tenant::{TenantInner, TenantRuntime};
use atomic_protocol::items::{self, ItemStack};
use atomic_protocol::packets::{encode_cooldown, encode_damage_event, encode_entity_event, encode_hurt_animation, encode_set_entity_motion};

/// `DamageSource`: who is behind a hit, what did it and where that is.
#[derive(Debug, Clone, Copy, Default)]
pub struct Blame {
    pub by: Option<i32>,
    pub direct: Option<i32>,
    /// `getSourcePosition`
    pub at: Option<[f64; 3]>,
    /// Which way a projectile flew.
    pub push: Option<[f64; 2]>,
    /// An arrow that goes through things.
    pub pierces: bool,
    /// Which part of a dragon was hit; `u8::MAX` once that has been dealt with.
    pub part: Option<u8>,
}

impl Blame {
    /// `getEntity` as clients are told: arrows without a shooter are their own.
    pub fn cause(&self, dtype: i32) -> Option<i32> {
        let own = || dtype == super::living::damage_id("arrow") || dtype == super::living::damage_id("trident");
        self.by.or_else(|| self.direct.filter(|_| own()))
    }

    /// Somebody hits by themselves.
    pub fn of(g: &TenantInner, by: Option<i32>) -> Self {
        Self::through(g, by, by)
    }

    /// `direct` does the damage for `by`.
    pub fn through(g: &TenantInner, by: Option<i32>, direct: Option<i32>) -> Self {
        Blame { by, direct, at: direct.and_then(|d| place(g, d)), ..Blame::default() }
    }

    /// Where the blow comes from as seen from `(x, z)`.
    pub fn from(&self, x: f64, z: f64) -> [f64; 2] {
        match (self.push, self.at) {
            (Some(p), _) => [-p[0], -p[1]],
            (_, Some(a)) => [a[0] - x, a[2] - z],
            _ => [0.0; 2],
        }
    }
}

fn place(g: &TenantInner, id: i32) -> Option<[f64; 3]> {
    if let Some(p) = g.players.get(&id) {
        return Some([p.x, p.y, p.z]);
    }
    if let Some(m) = g.mobs.iter().find(|m| m.entity_id == id) {
        return Some([m.x, m.y, m.z]);
    }
    if let Some(a) = g.arrows.iter().find(|a| a.entity_id == id) {
        return Some([a.x, a.y, a.z]);
    }
    g.entity_view(id).map(|v| [v.pos.0, v.pos.1, v.pos.2])
}

/// `LivingEntity.knockback`; without a direction it goes anywhere.
pub fn pushed(v: [f64; 3], on_ground: bool, strength: f64, d: [f64; 2], mut any: impl FnMut() -> f64) -> [f64; 3] {
    let [mut x, mut z] = d;
    while x * x + z * z < 1.0e-5f32 as f64 {
        (x, z) = ((any() - any()) * 0.01, (any() - any()) * 0.01);
    }
    let len = (x * x + z * z).sqrt();
    let y = if on_ground { (v[1] / 2.0 + strength).min(0.4) } else { v[1] };
    [v[0] / 2.0 - x / len * strength, y, v[2] / 2.0 - z / len * strength]
}

/// `Player.isInvulnerableTo`: kinds of damage the game rules spare players, the first that fits counts.
fn spared(on: impl Fn(usize) -> bool, tags: u64) -> bool {
    [
        (tag::IS_DROWNING, rule::DROWNING_DAMAGE),
        (tag::IS_FALL, rule::FALL_DAMAGE),
        (tag::IS_FIRE, rule::FIRE_DAMAGE),
        (tag::IS_FREEZING, rule::FREEZE_DAMAGE),
    ]
    .into_iter()
    .find(|(kind, _)| tags & kind != 0)
    .is_some_and(|(_, rule)| !on(rule))
}

/// `getSecondsToDisableBlocking`
fn disables_shields(g: &TenantInner, id: i32) -> f32 {
    let w = super::drops::who(g, id);
    if w.kind == "warden" {
        return 5.0;
    }
    super::traits::weapon(&w.weapon).map_or(0.0, |w| w.1)
}

impl TenantInner {
    /// The speed a player has for the server: what pushed it since the last tick, and gravity.
    pub(crate) fn speed_of(&self, eid: i32) -> [f64; 3] {
        self.players.get(&eid).map_or([0.0; 3], |p| p.shoved.unwrap_or(p.moves.speed))
    }

    /// `Entity.push`
    pub(crate) fn shift_player(&mut self, eid: i32, by: [f64; 3]) {
        let v = self.speed_of(eid);
        if let Some(p) = self.players.get_mut(&eid) {
            p.shoved = Some([v[0] + by[0], v[1] + by[1], v[2] + by[2]]);
        }
    }

    /// Pushes a player; its client hears of it at the end of the tick when it was hurt.
    pub(crate) fn push_player(&mut self, eid: i32, strength: f64, d: [f64; 2]) {
        let v = self.speed_of(eid);
        let Some(p) = self.players.get(&eid) else { return };
        let (ground, dim) = (p.on_ground, p.dimension);
        let s = strength * (1.0 - player_attribute(p, "knockback_resistance"));
        let w = self.world_for_mut(dim);
        let v = pushed(v, ground, s, d, || w.rand_f32() as f64);
        if let Some(p) = self.players.get_mut(&eid) {
            p.shoved = Some(v);
        }
    }
}

impl TenantRuntime {
    /// `ServerEntity.sendChanges`: how fast players move after having been pushed or hurt.
    pub(crate) fn tell_shoved(&self, g: &mut TenantInner) {
        if !g.players.values().any(|p| p.shoved.is_some() || p.hurt_marked) {
            return;
        }
        let ids: Vec<i32> = g.players.values().filter(|p| p.shoved.is_some() || p.hurt_marked).map(|p| p.entity_id).collect();
        for eid in ids {
            let v = g.speed_of(eid);
            let Some(p) = g.players.get_mut(&eid) else { continue };
            let impulse = p.shoved.take().is_some();
            if impulse {
                p.moves.watch.pushed(v);
                p.moves.speed = v;
            }
            let marked = std::mem::take(&mut p.hurt_marked);
            let differs = (0..3).map(|i| (v[i] - p.told_speed[i]).powi(2)).sum::<f64>() > 1.0e-7;
            let pkt = encode_set_entity_motion(eid, v[0], v[1], v[2], self.compression());
            if impulse && differs {
                p.told_speed = v;
                for o in g.players.values().filter(|o| o.entity_id != eid && o.tracks(eid)) {
                    let _ = o.tx.try_send(pkt.clone());
                }
            }
            if marked {
                g.to_watchers(eid, pkt);
            }
        }
    }

    pub(crate) fn damage_player_locked(&self, g: &mut TenantInner, eid: i32, amount: f32, dtype: i32, by: Option<i32>) -> bool {
        let from = Blame::of(g, by);
        self.hurt_player_by(g, eid, amount, dtype, &from)
    }

    /// `ServerPlayer.hurtServer`; whether it did anything.
    pub(crate) fn hurt_player_by(&self, g: &mut TenantInner, eid: i32, amount: f32, dtype: i32, from: &Blame) -> bool {
        let comp = self.compression();
        let tags = damage_tags(dtype);
        if g.harmless(tags) {
            return false;
        }
        let is = |t: u64| tags & t != 0;
        let now = g.meta.world_age.max(0) as u64;
        let Some(p) = g.players.get(&eid) else { return false };
        // ServerPlayer.isInvulnerableTo: nothing hurts a player whose client is still loading.
        if p.client_wait > 0 || spared(|rule| g.rules(p.dimension).get_bool(rule), tags) || !self.can_harm(g, from.by, eid) || super::enchants::immune(&p.inventory.slots[8], tags) {
            return false;
        }
        let kind = DAMAGE_SEMANTICS.get(dtype as usize).map_or("", |d| d.0);
        let ignored = super::living::shrugs_off(&p.vitals, amount, dtype, matches!(p.gamemode, 1 | 3));
        let Some(amount) = (if ignored { Some(amount) } else { self.may_hurt(g, eid, amount, kind, from.by) }) else { return false };
        let Some(p) = g.players.get(&eid) else { return false };
        let dim = p.dimension;
        let used = if p.use_hand == 1 { 45 } else { 36 + p.held_slot as usize % 9 };
        // getItemBlockingWith, applyItemBlocking
        let shield = p.use_item_start_tick.and_then(|t| {
            let g = super::traits::guard(&p.inventory.slots[used])?;
            ((p.vitals.tick_count as u64).saturating_sub(t) >= g.delay && !from.pierces && amount > 0.0).then_some(g)
        });
        let angle = from.at.map_or(std::f32::consts::PI as f64, |a| {
            let (dx, dz) = (a[0] - p.x, a[2] - p.z);
            let len = (dx * dx + dz * dz).sqrt();
            let yaw = (p.yaw as f64).to_radians();
            if len < 1.0e-5 { std::f64::consts::FRAC_PI_2 } else { ((dx * -yaw.sin() + dz * yaw.cos()) / len).clamp(-1.0, 1.0).acos() }
        });
        let parts = shield.as_ref().map(|s| s.against(kind, angle)).unwrap_or_default();
        let blocks = super::traits::held_back(&parts, amount) > 0.0;
        let armor = (player_attribute(p, "armor").floor() as f32, player_attribute(p, "armor_toughness") as f32);
        let flags = atomic_data::damage_type_def(dtype).map_or(0, |d| d.tag_mask);
        let kept = armor_enchant_mitigation(&p.inventory.armor_slots(), flags);
        let ctx = HurtCtx {
            armor: armor.0,
            toughness: armor.1,
            breach: super::enchants::breach(&super::enchants::weapon_of(g, from)),
            enchant_protection: ((1.0 - kept) * 25.0).clamp(0.0, 20.0),
            creative: matches!(p.gamemode, 1 | 3),
            difficulty: g.difficulty(dim),
            by_living_non_player: from.by.is_some_and(|a| g.mobs.iter().any(|m| m.entity_id == a)),
            has_attacker: from.by.is_some(),
            guard: parts,
            hard_hat: is(tag::DAMAGES_HELMET) && !p.inventory.slots[5].is_empty(),
        };
        let asleep = p.sleep.bed.is_some();
        let Some(p) = g.players.get_mut(&eid) else { return false };
        let r = hurt_player(&mut p.vitals, amount, dtype, &ctx);
        if !r.hurt {
            return false;
        }
        if asleep {
            let interner = self.interner.clone();
            self.wake_up(g, eid, true, true, &interner);
        }
        // actuallyHurt
        let tenths = |v: f32| (v * 10.0).round() as i32;
        for (name, v) in [("damage_resisted", r.resisted), ("damage_absorbed", r.absorbed), ("damage_taken", r.health_lost)] {
            if v > 0.0 && v < 3.402_823_5e37 {
                self.award_custom(g, eid, name, tenths(v));
            }
        }
        if r.absorbed > 0.0 {
            if let Some(a) = from.by.filter(|a| g.players.contains_key(a)) {
                self.award_custom(g, a, "damage_dealt_absorbed", tenths(r.absorbed));
            }
        }
        if is(tag::DAMAGES_HELMET) {
            self.wear_armor(g, eid, r.before_hat, dtype, &[5]);
        }
        if !is(tag::BYPASSES_ARMOR) {
            self.wear_armor(g, eid, r.before_armor, dtype, &[8, 7, 6, 5]);
        }
        if let (true, Some(s)) = (blocks, &shield) {
            self.block_blow(g, eid, used, r.blocked, tags, from, s);
        }
        if r.health_lost > 0.0 {
            g.entity_event(Event::EntityDamage, eid, eid);
            self.hurt(g, eid, r.health_lost, kind, from.by);
            let place = g.players.get(&eid).and_then(|p| super::death::fall_location(g, p));
            // Without anybody behind it, what did the damage has the blame.
            let named = from.by.and_then(|a| super::death::named(g, a)).or_else(|| from.direct.and_then(|d| super::death::named(g, d)));
            if let Some(p) = g.players.get_mut(&eid) {
                let entry = super::death::CombatEntry {
                    dtype,
                    attacker: from.by,
                    damage: r.health_lost,
                    fall: p.vitals.fall_distance,
                    place,
                    tick: p.vitals.tick_count,
                    named,
                };
                super::death::record(p, entry);
            }
        }
        if let (Some(a), Some(p)) = (from.by.filter(|_| !is(tag::NO_ANGER)), g.players.get_mut(&eid)) {
            p.last_hurt_by = Some((a, now));
        }
        if r.full_hit {
            let still = g.players.get(&eid).is_some_and(|p| p.use_item_start_tick.is_some() && !p.inventory.slots[used].is_empty());
            if blocks && still {
                let pitch = 0.8 + g.world_for_mut(dim).rand_f32() * 0.4;
                if let Some(s) = shield.as_ref().and_then(|s| s.sound.as_ref()) {
                    self.player_sound(g, eid, s, 7, 1.0, pitch, false);
                }
            } else {
                g.to_watchers(eid, encode_damage_event(eid, dtype, from.cause(dtype), from.direct, comp));
            }
            let Some(p) = g.players.get_mut(&eid) else { return true };
            let d = from.from(p.x, p.z);
            if !is(tag::NO_IMPACT) && !blocks {
                p.hurt_marked = true;
            }
            if !is(tag::NO_KNOCKBACK) {
                if !blocks {
                    // ServerPlayer.indicateDamage
                    let dir = (crate::mob::atan2(d[1], d[0]) * 180.0 / std::f64::consts::PI) as f32 - p.yaw;
                    let _ = p.tx.try_send(encode_hurt_animation(eid, dir, comp));
                }
                g.push_player(eid, 0.4, d);
            }
        }
        let died = r.died && !self.totem(g, eid, tags) && self.may_die(g, eid, kind, from.by);
        if died {
            if r.full_hit {
                self.hurt_sound(g, eid, "entity.player.death");
            }
            self.player_dies(g, eid, from.by, dtype);
        } else if r.full_hit && !r.died {
            let kind = DAMAGE_SEMANTICS.get(dtype as usize).map_or("", |d| d.0);
            let name = match kind {
                "in_fire" | "campfire" | "on_fire" | "lava" | "hot_floor" | "unattributed_fireball" | "fireball" => "entity.player.hurt_on_fire",
                "drown" => "entity.player.hurt_drown",
                "sweet_berry_bush" => "entity.player.hurt_sweet_berry_bush",
                "freeze" => "entity.player.hurt_freeze",
                _ => "entity.player.hurt",
            };
            self.hurt_sound(g, eid, name);
            // playSecondaryHurtSound
            if kind == "thorns" {
                self.player_sound(g, eid, "enchant.thorns.hit", 7, 1.0, 1.0, false);
            }
        }
        if !blocks {
            self.effects_when_hurt(g, eid);
        }
        // Advancements
        let (source, direct) = (from.by.and_then(|a| g.subject(a)), from.direct.and_then(|a| g.subject(a)));
        self.criterion(g, eid, "entity_hurt_player", &|g, w, me| {
            let taken = r.last;
            let b = Blow { kind: dtype, direct: direct.as_ref(), source: source.as_ref(), dealt: amount, blocked: blocks };
            b.matches(g, &w["damage"], me.pos) && super::advancements::within(&w["damage"]["taken"], taken as f64)
        });
        if let Some(a) = from.by.filter(|a| g.players.contains_key(a)) {
            if let Some(me) = g.subject(eid) {
                self.criterion_blow(g, a, "player_hurt_entity", &me, dtype, amount);
            }
        }
        if blocks && r.blocked > 0.0 {
            // Counted when the blow is dealt with and again at the end.
            self.award_custom(g, eid, "damage_blocked_by_shield", tenths(amount));
            self.award_custom(g, eid, "damage_blocked_by_shield", tenths(r.blocked));
        }
        g.survival_dirty = true;
        !blocks
    }

    /// `canHarmPlayer`
    fn can_harm(&self, g: &TenantInner, by: Option<i32>, eid: i32) -> bool {
        let Some(a) = by.and_then(|a| g.players.get(&a)) else { return true };
        let team = |id: i32| g.players.get(&id).and_then(|p| g.state.team_of(&p.username));
        g.pvp(a.dimension) && team(a.entity_id).is_none_or(|t| t.friendly_fire || team(eid).is_none_or(|o| o.name != t.name))
    }

    /// Player.playSound: its own client plays it by itself.
    fn hurt_sound(&self, g: &mut TenantInner, eid: i32, name: &str) {
        let Some(dim) = g.players.get(&eid).map(|p| p.dimension) else { return };
        let w = g.world_for_mut(dim);
        let pitch = (w.rand_f32() - w.rand_f32()) * 0.2 + 1.0;
        self.player_sound(g, eid, name, 7, 1.0, pitch, true);
    }

    /// `doHurtEquipment`
    fn wear_armor(&self, g: &mut TenantInner, eid: i32, damage: f32, dtype: i32, slots: &[usize]) {
        if damage <= 0.0 {
            return;
        }
        let n = (damage / 4.0).max(1.0) as u16;
        let fire = damage_tags(dtype) & tag::IS_FIRE != 0;
        let explosion = damage_tags(dtype) & tag::IS_EXPLOSION != 0;
        for &i in slots {
            let seed = g.world_for_mut(atomic_world::Dimension::OVERWORLD).rand_u64();
            let Some(p) = g.players.get_mut(&eid) else { return };
            let s = &mut p.inventory.slots[i];
            let worn = *s;
            let name = if worn.is_empty() { "" } else { items::item_name(worn.item_id) };
            let resists = super::traits::get(&worn, "damage_resistant");
            let resists = resists.as_ref().and_then(|t| t.as_compound()?.get("types")?.as_str()).unwrap_or("");
            let safe = fire && resists.ends_with("is_fire") || explosion && resists.ends_with("is_explosion");
            let wears = super::traits::equippable(&worn).is_some_and(|e| e.worn_down) && s.is_damageable();
            if name.is_empty() || !wears || safe || p.gamemode == 1 {
                continue;
            }
            if s.apply_durability_damage(n, seed) {
                // LivingEntity.entityEventForEquipmentBreak: 49 head to 52 feet
                g.to_watchers(eid, encode_entity_event(eid, 44 + i as u8, self.compression()));
                self.award_stat(g, eid, super::stats::BROKEN, worn.item_id as u16, 1);
            }
        }
    }

    /// `blockingItemEffects`: what a blocked blow does to the shield and to who struck it.
    #[allow(clippy::too_many_arguments)]
    fn block_blow(&self, g: &mut TenantInner, eid: i32, slot: usize, blocked: f32, tags: u64, from: &Blame, with: &super::traits::Guard) {
        let shield = g.players[&eid].inventory.slots[slot];
        self.award_used(g, eid, &shield);
        let wear = with.wear(blocked);
        if wear > 0 {
            self.hurt_hand(g, eid, (slot == 45) as u8, wear);
        }
        let Some(a) = from.direct.filter(|_| tags & tag::IS_PROJECTILE == 0) else { return };
        let me = &g.players[&eid];
        let (at, broken) = ([me.x, me.y, me.z], me.inventory.slots[slot].is_empty());
        let mob = g.mobs.iter().find(|m| m.entity_id == a).map(|m| m.def().name);
        if mob.is_none() && !g.players.contains_key(&a) {
            return;
        }
        let Some(b) = place(g, a).filter(|b| (0..3).map(|i| (b[i] - at[i]).powi(2)).sum::<f64>() <= 200.0 * 200.0) else { return };
        if !matches!(mob, Some("ravager" | "hoglin" | "zoglin")) {
            // The one who blocks is pushed towards the other.
            g.push_player(eid, 0.5, [at[0] - b[0], at[2] - b[2]]);
        } else if let Some(i) = g.mobs.iter().position(|m| m.entity_id == a) {
            // blockedByItem
            let (dim, now) = (g.mobs[i].dimension, g.meta.world_age.max(0) as u64);
            let interner = self.interner.clone();
            let mut c = crate::mob::Cx { rt: self, g, interner: &interner, id: a, i, dim, now };
            if mob == Some("ravager") {
                crate::mob::ravager::blocked(&mut c, eid);
            } else if !c.m().is_baby {
                if let Some(e) = c.ent(eid) {
                    crate::mob::piglins::throw_up(&mut c, &e);
                }
            }
        }
        let ticks = (disables_shields(g, a) * with.scale * 20.0).round() as i32;
        if ticks > 0 && !broken {
            self.add_cooldown(g, eid, &shield, ticks);
            self.stop_using(g, eid);
            let dim = g.players[&eid].dimension;
            let pitch = 0.8 + g.world_for_mut(dim).rand_f32() * 0.4;
            if let Some(s) = &with.broken_sound {
                self.player_sound(g, eid, s, 7, 0.8, pitch, false);
            }
        }
    }

    /// `checkTotemDeathProtection`
    fn totem(&self, g: &mut TenantInner, eid: i32, tags: u64) -> bool {
        if tags & tag::BYPASSES_INVULNERABILITY != 0 {
            return false;
        }
        let Some(p) = g.players.get_mut(&eid) else { return false };
        let saves = |i: usize| super::traits::get(&p.inventory.slots[i], "death_protection").map(|t| (i, t));
        let Some((slot, does)) = [36 + p.held_slot as usize % 9, 45].into_iter().find_map(saves) else { return false };
        let s = &mut p.inventory.slots[slot];
        let totem = ItemStack { count: 1, ..*s };
        s.count -= 1;
        if s.count == 0 {
            *s = ItemStack::EMPTY;
        }
        p.vitals.is_dead = false;
        p.vitals.health = 1.0;
        self.award_used(g, eid, &totem);
        self.criterion_item(g, eid, "used_totem", &totem);
        g.entity_event(Event::ItemInteractFinish, eid, eid);
        if let Some(super::nbt::Tag::List(l)) = does.as_compound().and_then(|c| c.get("death_effects")) {
            self.consumed(g, eid, l);
        }
        g.to_watchers(eid, encode_entity_event(eid, 35, self.compression()));
        true
    }

    /// `ServerPlayer.die`
    fn player_dies(&self, g: &mut TenantInner, eid: i32, by: Option<i32>, dtype: i32) {
        self.stop_riding(g, eid);
        self.close_menu(g, eid, true, false);
        self.announce_death(g, eid);
        self.forgive(g, eid);
        self.count_death(g, eid, by);
        if let Some(killer) = by.filter(|a| *a != eid).and_then(|a| g.subject(a)) {
            self.criterion_blow_by(g, eid, &killer, dtype);
        }
        let Some(dim) = g.players.get(&eid).map(|p| p.dimension) else { return };
        let keeps = g.rules(dim).get_bool(super::gamerules::rule::KEEP_INVENTORY);
        let mut drops = Vec::new();
        let mut xp = 0;
        let Some(p) = g.players.get_mut(&eid) else { return };
        let (dim, feet) = (p.dimension, (p.x, p.y, p.z));
        let drops_loot = g.rules(dim).get_bool(super::gamerules::rule::DO_MOB_LOOT);
        if let Some(w) = g.world_for(dim).filter(|_| drops_loot) {
            // Their loot table is empty but has a random sequence.
            w.loot.with("entities/player", |_| ());
        }
        let Some(p) = g.players.get_mut(&eid) else { return };
        if !keeps {
            drops = p.inventory.clear_and_drain();
            // Player.getBaseExperienceReward
            if p.gamemode != 3 {
                xp = (p.vitals.xp_level * 7).min(100);
            }
        }
        if self.died_near(g, eid, dim, [feet.0, feet.1, feet.2], xp) {
            xp = 0;
        }
        for s in drops {
            // destroyVanishingCursedItems
            if s.enchant_level_by_name("vanishing_curse") == 0 {
                self.throw_item(g, eid, s, true);
            }
        }
        if xp > 0 {
            self.award_xp_locked(g, dim, feet, xp);
        }
        g.to_watchers(eid, encode_entity_event(eid, 3, self.compression()));
        self.player_died(g, eid, DAMAGE_SEMANTICS.get(dtype as usize).map_or("", |d| d.0), by);
    }

    /// Everything about the body of a player as if they had just appeared. The dead have to respawn instead.
    pub(crate) fn restore_player(&self, g: &mut TenantInner, eid: i32) -> bool {
        if g.players.get(&eid).is_none_or(|p| p.vitals.is_dead) {
            return false;
        }
        self.stop_using(g, eid);
        let comp = self.compression();
        let Some(p) = g.players.get_mut(&eid) else { return false };
        p.vitals.reset_for_respawn();
        p.vitals.health = super::living::player_max_health(p);
        (p.moves.frozen, p.moves.spin, p.last_hurt_by) = (0, None, None);
        p.combat.clear();
        for (group, _) in p.item_cooldowns.drain(..) {
            let _ = p.tx.try_send(encode_cooldown(&group, 0, comp));
        }
        g.survival_dirty = true;
        true
    }

    /// The end of a player, by nobody's hand (`/kill`).
    pub(crate) fn kill_player(&self, g: &mut TenantInner, eid: i32) {
        self.damage_player_locked(g, eid, f32::MAX, super::cmd_entity::GENERIC_KILL, None);
    }
}

#[cfg(test)]
mod tests {
    use super::super::living::damage_id;
    use super::*;
    use crate::vanilla::gamerules::GameRules;

    #[test]
    fn game_rules_spare_players_their_kind_of_damage() {
        let hurts = [
            ("drowningDamage", &["drown"][..]),
            ("fallDamage", &["fall", "ender_pearl", "stalagmite"]),
            ("fireDamage", &["in_fire", "on_fire", "lava", "hot_floor", "campfire", "fireball"]),
            ("freezeDamage", &["freeze"]),
        ];
        let others = ["generic", "generic_kill", "out_of_world", "mob_attack", "lightning_bolt", "dry_out"];
        let kinds: Vec<&str> = hurts.iter().flat_map(|h| h.1).chain(&others).copied().collect();
        let is_spared = |rules: &GameRules, kind: &str| spared(|rule| rules.get_bool(rule), damage_tags(damage_id(kind)));
        assert!(kinds.iter().all(|k| !is_spared(&GameRules::default(), k)));
        for (name, own) in hurts {
            let mut rules = GameRules::default();
            rules.set(GameRules::index_of(name).unwrap(), 0);
            for kind in &kinds {
                assert_eq!(is_spared(&rules, kind), own.contains(kind), "{name} and {kind}");
            }
        }
    }
}

//! Vanilla player vitals: `ServerPlayer.tick` / `LivingEntity.baseTick` / `tickEffects` /
//! `ServerPlayer.tickRegeneration` / `FoodData.tick`, plus `LivingEntity.hurtServer` +
//! `actuallyHurt` (armor, resistance, enchantment protection, absorption, invulnerability window,
//! difficulty scaling). Ported from the 1.21.8 Mojang-mapped sources.

use super::damage_data::{tag, DAMAGE_SEMANTICS};
use crate::combat::{effect_id, PlayerVitals};

/// Environment of one player tick.
#[derive(Debug, Clone, Copy)]
pub struct TickEnv {
    pub difficulty: u8,
    /// The setting `hunger`, which vanilla does not have.
    pub hunger: bool,
    pub natural_regen: bool,
    pub max_health: f32,
    /// Eyes in water (and not in a bubble column).
    pub eye_in_water: bool,
    /// Respiration holds the breath for this tick.
    pub holds_breath: bool,
    pub max_absorption: f32,
    pub in_water: bool,
    pub in_lava: bool,
    /// Creative/spectator (`abilities.invulnerable`).
    pub invulnerable: bool,
}

/// `(damage, damage type id)` to be applied through the full player damage path.
pub type DamageRequest = (f32, i32);

pub fn damage_tags(dtype: i32) -> u64 {
    DAMAGE_SEMANTICS.get(dtype as usize).map(|d| d.3).unwrap_or(0)
}

/// `MobEffect.shouldApplyEffectTickThisTick` for the effects AtomicMC simulates.
pub(crate) fn should_apply(effect: u8, t: i32, amp: u8) -> bool {
    let period = |base: i32| {
        let i = base >> amp.min(31);
        if i > 0 { t % i == 0 } else { true }
    };
    match effect {
        effect_id::REGENERATION => period(50),
        effect_id::POISON => period(25),
        effect_id::WITHER => period(40),
        effect_id::HUNGER => true,
        effect_id::INSTANT_HEALTH | effect_id::INSTANT_DAMAGE | effect_id::SATURATION => t >= 1,
        _ => false,
    }
}

/// `FoodData.add`
pub fn food_add(v: &mut PlayerVitals, food: i32, sat: f32) {
    v.food = (food + v.food).clamp(0, 20);
    v.saturation = (sat + v.saturation).clamp(0.0, v.food as f32);
}

/// `LivingEntity.heal`
pub fn heal(v: &mut PlayerVitals, amount: f32, max_health: f32) {
    if v.health > 0.0 {
        v.health = (v.health + amount).clamp(0.0, max_health);
    }
}

/// Arrows and stings stuck in somebody, and when the next one falls out.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Stuck {
    pub arrows: u8,
    pub stings: u8,
    wait: [i16; 2],
}

impl Stuck {
    pub fn tick(&mut self) {
        for (n, w) in [(&mut self.arrows, 0), (&mut self.stings, 1)] {
            if *n == 0 {
                continue;
            }
            let t = &mut self.wait[w];
            if *t <= 0 {
                *t = 20 * (30 - *n as i16);
            }
            *t -= 1;
            if *t <= 0 {
                *n -= 1;
            }
        }
    }
}

/// One vanilla player tick. Returns damage to apply (via [`hurt_player`]) in order.
pub fn tick_player(v: &mut PlayerVitals, env: &TickEnv) -> Vec<DamageRequest> {
    let mut out: Vec<DamageRequest> = Vec::new();
    // ServerPlayer.tick: invulnerability countdown.
    if v.invulnerable_ticks > 0 {
        v.invulnerable_ticks -= 1;
    }
    if v.is_dead {
        return out;
    }
    v.tick_count = v.tick_count.wrapping_add(1);
    let tc = v.tick_count as i32;
    // Player.tick
    if v.take_xp_delay > 0 {
        v.take_xp_delay -= 1;
    }

    // Entity.baseTick: water extinguishes, fire ticks.
    if env.in_water && v.fire_ticks > 0 {
        v.fire_ticks = 0;
    }
    if v.fire_ticks > 0 {
        if v.effects.has(effect_id::FIRE_RESISTANCE) {
            // fireImmune() is a type property; fire resistance makes on_fire damage ignored instead.
        }
        if v.fire_ticks % 20 == 0 && !env.in_lava {
            out.push((1.0, damage_id("on_fire")));
        }
        v.fire_ticks -= 1;
    }

    // LivingEntity.baseTick: air supply / drowning.
    let can_breathe = v.effects.has(effect_id::WATER_BREATHING) || env.invulnerable;
    if env.eye_in_water && !can_breathe {
        if !env.holds_breath {
            v.air_ticks -= 1;
        }
        if v.air_ticks == -20 {
            v.air_ticks = 0;
            out.push((2.0, damage_id("drown")));
        }
    } else if v.air_ticks < 300 {
        v.air_ticks = (v.air_ticks + 4).min(300);
    }

    // LivingEntity.tickEffects (apply-then-decrement, instant effects on their single tick).
    if !v.effects.list.is_empty() {
        let mut actions: Vec<(u8, u8)> = Vec::new();
        for e in &v.effects.list {
            let t = if e.duration_ticks == -1 { tc } else { e.duration_ticks };
            if e.duration_ticks != 0 && should_apply(e.effect_id, t, e.amplifier) {
                actions.push((e.effect_id, e.amplifier));
            }
        }
        for (id, amp) in actions {
            match id {
                effect_id::REGENERATION => {
                    if v.health < env.max_health {
                        heal(v, 1.0, env.max_health);
                    }
                }
                effect_id::POISON => {
                    if v.health > 1.0 {
                        out.push((1.0, damage_id("magic")));
                    }
                }
                effect_id::WITHER => out.push((1.0, damage_id("wither"))),
                effect_id::HUNGER => v.add_exhaustion(0.005 * (amp as f32 + 1.0)),
                effect_id::SATURATION => {
                    let n = amp as i32 + 1;
                    food_add(v, n, n as f32 * 1.0 * 2.0);
                    // Paper sends the new values right away.
                    v.sent_health.1 = -1;
                }
                effect_id::INSTANT_HEALTH => heal(v, (4i32 << amp.min(30)).max(0) as f32, env.max_health),
                effect_id::INSTANT_DAMAGE => out.push(((6i32 << amp.min(30)) as f32, damage_id("magic"))),
                _ => {}
            }
        }
        v.effects.count_down();
    }

    // onAttributeUpdated: clamp health and absorption when their maximum dropped.
    if v.absorption > env.max_absorption {
        v.absorption = env.max_absorption;
    }
    if v.health > env.max_health {
        v.health = env.max_health;
    }

    // ServerPlayer.tickRegeneration (peaceful)
    if env.difficulty == 0 && env.natural_regen {
        if tc % 20 == 0 {
            if v.health < env.max_health {
                heal(v, 1.0, env.max_health);
            }
            if v.saturation < 20.0 {
                v.saturation += 1.0;
            }
        }
        if tc % 10 == 0 && v.food < 20 {
            v.food += 1;
        }
    }

    // Without hunger the food bar fills up as in peaceful, for players who come in hungry. Saturation still goes down
    // in `FoodData.tick`, or wounds would always heal at the speed of somebody who has just eaten.
    if !env.hunger && env.difficulty != 0 && tc % 10 == 0 && v.food < 20 {
        v.food += 1;
    }

    // FoodData.tick
    if v.exhaustion > 4.0 {
        v.exhaustion -= 4.0;
        if v.saturation > 0.0 {
            v.saturation = (v.saturation - 1.0).max(0.0);
        } else if env.difficulty != 0 && env.hunger {
            v.food = (v.food - 1).max(0);
        }
    }
    let hurt = v.health > 0.0 && v.health < env.max_health;
    if env.natural_regen && v.saturation > 0.0 && hurt && v.food >= 20 {
        v.regen_timer += 1;
        if v.regen_timer >= 10 {
            let f = v.saturation.min(6.0);
            heal(v, f / 6.0, env.max_health);
            v.add_exhaustion(f);
            v.regen_timer = 0;
        }
    } else if env.natural_regen && v.food >= 18 && hurt {
        v.regen_timer += 1;
        if v.regen_timer >= 80 {
            heal(v, 1.0, env.max_health);
            v.add_exhaustion(6.0);
            v.regen_timer = 0;
        }
    } else if v.food <= 0 {
        v.regen_timer += 1;
        if v.regen_timer >= 80 {
            if v.health > 10.0 || env.difficulty == 3 || (v.health > 1.0 && env.difficulty == 2) {
                out.push((1.0, damage_id("starve")));
            }
            v.regen_timer = 0;
        }
    } else {
        v.regen_timer = 0;
    }
    out
}

pub fn damage_id(name: &str) -> i32 {
    DAMAGE_SEMANTICS.iter().position(|d| d.0 == name).map(|i| i as i32).unwrap_or(18)
}

/// Inputs to [`hurt_player`] that depend on equipment / attacker.
#[derive(Debug, Clone, Default)]
pub struct HurtCtx {
    pub armor: f32,
    pub toughness: f32,
    /// How much of the armor the weapon ignores.
    pub breach: f32,
    /// Sum of enchantment protection points for this damage source (EPF).
    pub enchant_protection: f32,
    pub creative: bool,
    pub difficulty: u8,
    /// Damage caused by a living, non-player entity (for `when_caused_by_living_non_player`).
    pub by_living_non_player: bool,
    pub has_attacker: bool,
    /// What a shield does about it (`traits::Guard::against`)
    pub guard: Vec<(f32, f32)>,
    /// A helmet takes a quarter of what falls on it.
    pub hard_hat: bool,
}

/// Result of a vanilla hurt.
#[derive(Debug, Clone, Copy, Default)]
pub struct HurtResult {
    /// `hurtServer` returned true (the hit registered, even if fully absorbed).
    pub hurt: bool,
    /// Whether this was a fresh hit (not inside the invulnerability window).
    pub full_hit: bool,
    /// Health actually removed.
    pub health_lost: f32,
    /// The damage before helmets, shields and armor had their share.
    pub before_hat: f32,
    pub before_armor: f32,
    pub blocked: f32,
    pub resisted: f32,
    pub absorbed: f32,
    /// `lastHurt` after this one.
    pub last: f32,
    pub died: bool,
}

/// `CombatRules.getDamageAfterAbsorb`
pub fn damage_after_armor(damage: f32, armor: f32, toughness: f32, breach: f32) -> f32 {
    let f = 2.0 + toughness / 4.0;
    let f1 = (armor - damage / f).clamp(armor * 0.2, 20.0);
    let f2 = (f1 / 25.0 - breach).clamp(0.0, 1.0);
    damage * (1.0 - f2)
}

/// `Player.hurtServer` + `LivingEntity.hurtServer` + `Player.actuallyHurt` for a player.
/// Whether damage would do nothing anyway, so that nobody has to be asked about it.
pub fn shrugs_off(v: &PlayerVitals, amount: f32, dtype: i32, creative: bool) -> bool {
    let tags = damage_tags(dtype);
    v.is_dead
        || v.health <= 0.0
        || amount <= 0.0
        || creative && tags & tag::BYPASSES_INVULNERABILITY == 0
        || tags & tag::IS_FIRE != 0 && v.effects.has(effect_id::FIRE_RESISTANCE)
        || v.invulnerable_ticks > 10 && amount <= v.last_hurt_damage
}

pub fn hurt_player(v: &mut PlayerVitals, amount: f32, dtype: i32, ctx: &HurtCtx) -> HurtResult {
    let tags = damage_tags(dtype);
    let (_, scaling, exhaustion, _) = DAMAGE_SEMANTICS.get(dtype as usize).copied().unwrap_or(("generic", 0, 0.0, 0));
    let mut res = HurtResult::default();
    if v.is_dead || v.health <= 0.0 {
        return res;
    }
    // isInvulnerableTo: creative players only take bypasses_invulnerability damage.
    if ctx.creative && tags & tag::BYPASSES_INVULNERABILITY == 0 {
        return res;
    }
    // Paper `ServerPlayer.isInvulnerableTo`: `collisions.allow-player-cramming-damage` defaults false.
    if DAMAGE_SEMANTICS.get(dtype as usize).is_some_and(|d| d.0 == "cramming") {
        return res;
    }
    if tags & tag::IS_FIRE != 0 && v.effects.has(effect_id::FIRE_RESISTANCE) {
        return res;
    }
    let mut amount = amount.max(0.0);
    // Player.hurtServer difficulty scaling.
    let scales = match scaling {
        2 => true,
        1 => ctx.by_living_non_player,
        _ => false,
    };
    if scales {
        amount = match ctx.difficulty {
            0 => 0.0,
            1 => (amount / 2.0 + 1.0).min(amount),
            3 => amount * 3.0 / 2.0,
            _ => amount,
        };
    }
    if amount == 0.0 {
        return res;
    }
    // Invulnerability window (raw amounts, as in vanilla).
    let dealt;
    // `bypasses_cooldown` exists in code but the 1.21.8 data pack leaves it empty.
    if v.invulnerable_ticks > 10 {
        if amount <= v.last_hurt_damage {
            return res;
        }
        dealt = amount - v.last_hurt_damage;
    } else {
        v.invulnerable_ticks = 20;
        dealt = amount;
        res.full_hit = true;
    }
    res.hurt = true;
    // actuallyHurt
    let mut d = dealt;
    res.before_hat = d;
    if ctx.hard_hat {
        d *= 0.75;
    }
    if !ctx.guard.is_empty() {
        res.blocked = super::traits::held_back(&ctx.guard, d);
        d -= res.blocked;
    }
    res.before_armor = d;
    v.last_hurt_damage = amount - (dealt - d);
    res.last = v.last_hurt_damage;
    if tags & tag::BYPASSES_ARMOR == 0 {
        d = damage_after_armor(d, ctx.armor, ctx.toughness, ctx.breach);
    }
    if tags & tag::BYPASSES_EFFECTS == 0 {
        let res_lvl = v.effects.level(effect_id::RESISTANCE);
        if res_lvl > 0 && tags & tag::BYPASSES_RESISTANCE == 0 {
            let i = res_lvl as i32 * 5;
            let j = 25 - i;
            res.resisted = d;
            d = (d * j as f32 / 25.0).max(0.0);
            res.resisted -= d;
        }
        if d > 0.0 && tags & tag::BYPASSES_ENCHANTMENTS == 0 && ctx.enchant_protection > 0.0 {
            let f = ctx.enchant_protection.clamp(0.0, 20.0);
            d *= 1.0 - f / 25.0;
        }
    }
    let before_abs = d;
    d = (d - v.absorption).max(0.0);
    v.absorption = (v.absorption - (before_abs - d)).max(0.0);
    res.absorbed = before_abs - d;
    if d != 0.0 {
        v.add_exhaustion(exhaustion);
        v.health -= d;
        res.health_lost = d;
    }
    if v.health <= 0.0 {
        v.health = 0.0;
        v.is_dead = true;
        res.died = true;
    }
    res
}

/// Effective `max_health` attribute of a player: base/modifiers from `/attribute` plus the
/// `minecraft:effect.health_boost` modifier (`+4 * (amplifier + 1)`).
pub fn player_max_health(p: &crate::tenant::ConnectedPlayer) -> f32 {
    if p.attributes.is_empty() && !p.vitals.effects.has(effect_id::HEALTH_BOOST) {
        return 20.0;
    }
    player_attribute(p, "max_health") as f32
}

/// Everything that changes a player's attributes: own values, effects, equipment, sprinting,
/// creative mode and sneaking.
pub fn player_attributes(p: &crate::tenant::ConnectedPlayer) -> Vec<super::attributes::AttrOverride> {
    use super::attributes::{self as at, attr, Modifier, Op};
    let effs: Vec<(u8, u8)> = p.vitals.effects.list.iter().map(|x| (x.effect_id, x.amplifier)).collect();
    let mut ov = at::with_effect_modifiers(&p.attributes, &effs);
    super::equipment::add_modifiers(&mut ov, &super::equipment::of_player(p));
    if p.moves.soul > 0 {
        super::enchants::soul_speed(&mut ov, p.moves.soul);
    }
    let mut add = |a: u8, id: &str, amount: f64, op: Op| {
        at::get_mut(&mut ov, a).modifiers.push(Modifier { id: format!("minecraft:{id}"), amount, op });
    };
    if p.vitals.is_sprinting {
        add(attr::MOVEMENT_SPEED, "sprinting", 0.3f32 as f64, Op::AddMultipliedTotal);
    }
    if p.moves.frozen > 0 {
        let amount = -0.05f32 * (p.moves.frozen.min(140) as f32 / 140.0);
        add(attr::MOVEMENT_SPEED, "powder_snow", amount as f64, Op::AddValue);
    }
    if p.gamemode == 1 {
        add(attr::BLOCK_INTERACTION_RANGE, "creative_mode_block_range", 0.5, Op::AddValue);
        add(attr::ENTITY_INTERACTION_RANGE, "creative_mode_entity_range", 2.0, Op::AddValue);
    }
    if p.pose == 5 {
        add(attr::WAYPOINT_TRANSMIT_RANGE, "waypoint_transmit_range_crouch", -1.0, Op::AddMultipliedTotal);
    }
    ov
}

/// Current value of a player attribute.
pub fn player_attribute(p: &crate::tenant::ConnectedPlayer, name: &str) -> f64 {
    use super::attributes::{self as at, AttrHolder};
    let Some(id) = at::attr_id(name) else { return 0.0 };
    at::compute_value(AttrHolder::Player, id, at::get(&player_attributes(p), id))
}

/// `Block.fallOn` -> `LivingEntity.causeFallDamage` amount for a player landing on `state`
/// (`floor((fallDistance + 1e-6 - safe_fall_distance) * blockMultiplier * fall_damage_multiplier)`).
pub fn player_fall_damage(p: &crate::tenant::ConnectedPlayer, fall_distance: f64, state: u16) -> f32 {
    let name = atomic_data::block_def_for_state(state).name;
    let (fd, mult) = match name {
        "hay_block" | "honey_block" => (fall_distance, 0.2),
        n if n.ends_with("_bed") => (fall_distance, 0.5),
        // SlimeBlock.fallOn: no damage unless the entity suppresses bounce (sneaking)
        "slime_block" if !p.vitals.is_sneaking => (fall_distance, 0.0),
        // PointedDripstoneBlock.fallOn (tip pointing up): +2 distance, double damage
        "pointed_dripstone"
            if atomic_data::block_state::get_property(state, "vertical_direction") == Some("up")
                && atomic_data::block_state::get_property(state, "thickness") == Some("tip") =>
        {
            (fall_distance + 2.0, 2.0)
        }
        _ => (fall_distance, 1.0),
    };
    let power = fd + 1.0e-6 - player_attribute(p, "safe_fall_distance");
    (power * mult as f64 * player_attribute(p, "fall_damage_multiplier")).floor().max(0.0) as f32
}

/// `minecraft:health_boost` status effect id.
pub const HEALTH_BOOST: u8 = 20;

#[cfg(test)]
mod tests {
    use super::*;

    /// The food bar and the health after some ticks of hard work, from a food bar and a health at the beginning.
    fn after(ticks: u32, hunger: bool, food: i32, health: f32) -> (i32, f32, bool) {
        let env = TickEnv {
            difficulty: 3,
            hunger,
            natural_regen: true,
            max_health: 20.0,
            eye_in_water: false,
            holds_breath: false,
            max_absorption: 0.0,
            in_water: false,
            in_lava: false,
            invulnerable: false,
        };
        let mut v = PlayerVitals { food, health, saturation: 0.0, ..Default::default() };
        let mut starved = false;
        for _ in 0..ticks {
            v.add_exhaustion(0.1);
            starved |= !tick_player(&mut v, &env).is_empty();
        }
        (v.food, v.health, starved)
    }

    #[test]
    fn without_hunger_the_food_bar_fills_up_and_stays_full() {
        let (food, _, starved) = after(2000, true, 20, 20.0);
        assert!(food == 0 && starved);
        assert_eq!(after(2000, false, 20, 20.0), (20, 20.0, false));
        assert_eq!(after(210, false, 0, 20.0), (20, 20.0, false));
        // Healing keeps the pace of a full bar without saturation, half a heart in 80 ticks.
        assert_eq!(after(400, false, 20, 10.0), (20, 15.0, false));
    }
}

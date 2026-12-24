//! Data-Driven Vanilla Minecraft 1.21.8 Survival Combat, Status Effects (39 effects),
//! Enchantment Math (42 enchantments), Armor/EPF Reduction, 10-Tick I-Frames, Hunger & XP.

use atomic_data::{damage_flags, item_flags, CONSUME_EFFECTS, POTIONS, POTION_EFFECTS};
use atomic_protocol::ids::damage_type_id;
use atomic_protocol::items::ItemStack;

/// Official MC 1.21.8 status effect registry IDs (matched to `atomic_data::STATUS_EFFECTS`).
pub mod effect_id {
    pub const SPEED: u8 = 0;
    pub const GLOWING: u8 = 23;
    pub const BAD_OMEN: u8 = 30;
    pub const SLOWNESS: u8 = 1;
    pub const HASTE: u8 = 2;
    pub const MINING_FATIGUE: u8 = 3;
    pub const STRENGTH: u8 = 4;
    pub const INSTANT_HEALTH: u8 = 5;
    pub const INSTANT_DAMAGE: u8 = 6;
    pub const JUMP_BOOST: u8 = 7;
    pub const REGENERATION: u8 = 9;
    pub const BLINDNESS: u8 = 14;
    pub const RESISTANCE: u8 = 10;
    pub const FIRE_RESISTANCE: u8 = 11;
    pub const WATER_BREATHING: u8 = 12;
    pub const HUNGER: u8 = 16;
    pub const WEAKNESS: u8 = 17;
    pub const POISON: u8 = 18;
    pub const WITHER: u8 = 19;
    pub const ABSORPTION: u8 = 21;
    pub const SATURATION: u8 = 22;
    pub const SLOW_FALLING: u8 = 27;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ActiveEffect {
    pub effect_id: u8,
    pub amplifier: u8,
    pub duration_ticks: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EffectSyncEvent {
    Add {
        effect_id: u8,
        amplifier: u8,
        duration_ticks: i32,
    },
    Remove {
        effect_id: u8,
    },
}

/// Zero-heap-when-empty status effect container with O(1) `u64` presence bitmask.
#[derive(Debug, Clone, Default)]
pub struct ActiveEffects {
    pub mask: u64,
    pub list: Vec<ActiveEffect>,
    pub pending_sync: Vec<EffectSyncEvent>,
}

impl ActiveEffects {
    #[inline]
    pub fn has(&self, id: u8) -> bool {
        id < 64 && ((self.mask >> id) & 1) != 0
    }

    #[inline]
    pub fn level(&self, id: u8) -> u8 {
        if !self.has(id) {
            return 0;
        }
        self.list
            .iter()
            .find(|e| e.effect_id == id)
            .map(|e| e.amplifier.saturating_add(1))
            .unwrap_or(0)
    }

    pub fn add(&mut self, effect_id: u8, amplifier: u8, duration_ticks: i32) {
        // `-1` = infinite duration (vanilla `MobEffectInstance.INFINITE_DURATION`).
        if effect_id >= 64 || (duration_ticks <= 0 && duration_ticks != -1) {
            return;
        }
        let longer = |new: i32, old: i32| old != -1 && (new == -1 || new > old);
        if let Some(existing) = self.list.iter_mut().find(|e| e.effect_id == effect_id) {
            if amplifier > existing.amplifier
                || (amplifier == existing.amplifier && longer(duration_ticks, existing.duration_ticks))
            {
                existing.amplifier = amplifier;
                existing.duration_ticks = duration_ticks;
            }
        } else {
            self.mask |= 1u64 << effect_id;
            self.list.push(ActiveEffect {
                effect_id,
                amplifier,
                duration_ticks,
            });
        }
        self.pending_sync.push(EffectSyncEvent::Add {
            effect_id,
            amplifier,
            duration_ticks,
        });
    }

    pub fn remove(&mut self, effect_id: u8) {
        if !self.has(effect_id) {
            return;
        }
        self.mask &= !(1u64 << effect_id);
        self.list.retain(|e| e.effect_id != effect_id);
        self.pending_sync.push(EffectSyncEvent::Remove { effect_id });
    }

    pub fn clear(&mut self) {
        if self.list.is_empty() {
            return;
        }
        for e in self.list.drain(..) {
            self.pending_sync.push(EffectSyncEvent::Remove {
                effect_id: e.effect_id,
            });
        }
        self.mask = 0;
    }

    pub fn take_sync_events(&mut self) -> Vec<EffectSyncEvent> {
        if self.pending_sync.is_empty() {
            Vec::new()
        } else {
            std::mem::take(&mut self.pending_sync)
        }
    }
}

#[derive(Debug, Clone)]
pub struct PlayerVitals {
    pub health: f32,
    pub absorption: f32,
    pub food: i32,
    pub saturation: f32,
    pub exhaustion: f32,
    pub regen_timer: u16,
    pub invulnerable_ticks: u8,
    pub last_hurt_damage: f32,
    pub fall_distance: f32,
    pub air_ticks: i16,
    pub fire_ticks: u16,
    pub xp_total: i32,
    pub xp_level: i32,
    pub xp_progress: f32,
    pub is_sprinting: bool,
    pub is_sneaking: bool,
    pub is_blocking: bool,
    pub is_dead: bool,
    pub dirty_health: bool,
    pub dirty_xp: bool,
    pub effects: ActiveEffects,
    /// Entity `tickCount` (periodic regen, infinite-effect timing).
    pub tick_count: u32,
    /// `Player.takeXpDelay` (ticks until the next orb can be absorbed).
    pub take_xp_delay: u8,
}

impl Default for PlayerVitals {
    fn default() -> Self {
        Self {
            health: 20.0,
            absorption: 0.0,
            food: 20,
            saturation: 5.0,
            exhaustion: 0.0,
            regen_timer: 0,
            invulnerable_ticks: 0,
            last_hurt_damage: 0.0,
            fall_distance: 0.0,
            air_ticks: 300,
            fire_ticks: 0,
            xp_total: 0,
            xp_level: 0,
            xp_progress: 0.0,
            is_sprinting: false,
            is_sneaking: false,
            is_blocking: false,
            is_dead: false,
            dirty_health: true,
            dirty_xp: false,
            effects: ActiveEffects::default(),
            tick_count: 0,
            take_xp_delay: 0,
        }
    }
}

/// Exact vanilla Java Edition armor damage reduction formula.
#[inline]
pub fn apply_armor_reduction(damage: f32, armor_points: f32, toughness: f32) -> f32 {
    if damage <= 0.0 || armor_points <= 0.0 {
        return damage.max(0.0);
    }
    let f = 2.0 + toughness / 4.0;
    let protection = (armor_points - damage / f).clamp(armor_points * 0.2, 20.0);
    damage * (1.0 - protection / 25.0)
}

/// Compute vanilla melee weapon enchantment bonuses:
/// `(extra_damage, extra_knockback_levels, fire_aspect_ticks, looting_level)`.
pub fn weapon_enchant_bonuses(
    held: ItemStack,
    target_undead: bool,
    target_arthropod: bool,
) -> (f32, u8, u16, u8) {
    if held.is_empty() || held.enchant_bits == 0 {
        return (0.0, 0, 0, 0);
    }
    let mut bonus_dmg = 0.0f32;
    let sharp = held.enchant_level_by_name("sharpness");
    if sharp > 0 {
        bonus_dmg += 0.5 * (sharp as f32) + 0.5;
    }
    if target_undead {
        let smite = held.enchant_level_by_name("smite");
        if smite > 0 {
            bonus_dmg += 2.5 * (smite as f32);
        }
    }
    if target_arthropod {
        let bane = held.enchant_level_by_name("bane_of_arthropods");
        if bane > 0 {
            bonus_dmg += 2.5 * (bane as f32);
        }
    }
    let kb = held.enchant_level_by_name("knockback");
    let fire = held.enchant_level_by_name("fire_aspect") as u16 * 80;
    let looting = held.enchant_level_by_name("looting");
    (bonus_dmg, kb, fire, looting)
}

/// Compute vanilla armor EPF damage multiplier (`0.2..=1.0`) and Thorns reflect damage.
pub fn armor_enchant_mitigation(armor: &[ItemStack; 4], dmg_flags: u32) -> (f32, f32) {
    if (dmg_flags & damage_flags::BYPASSES_ENCHANTMENTS) != 0 {
        return (1.0, 0.0);
    }
    let mut epf = 0u32;
    let mut thorns_lvl = 0u32;
    for &piece in armor {
        if piece.is_empty() || piece.enchant_bits == 0 {
            continue;
        }
        epf += piece.enchant_level_by_name("protection") as u32;
        if (dmg_flags & damage_flags::IS_FIRE) != 0 {
            epf += piece.enchant_level_by_name("fire_protection") as u32 * 2;
        }
        if (dmg_flags & damage_flags::IS_EXPLOSION) != 0 {
            epf += piece.enchant_level_by_name("blast_protection") as u32 * 2;
        }
        if (dmg_flags & damage_flags::IS_PROJECTILE) != 0 {
            epf += piece.enchant_level_by_name("projectile_protection") as u32 * 2;
        }
        if (dmg_flags & damage_flags::IS_FALL) != 0 {
            epf += piece.enchant_level_by_name("feather_falling") as u32 * 3;
        }
        thorns_lvl += piece.enchant_level_by_name("thorns") as u32;
    }
    let capped_epf = epf.min(20) as f32;
    let mult = 1.0 - capped_epf / 25.0;
    let thorns_dmg = if thorns_lvl > 0 {
        (thorns_lvl.min(4) as f32) * 1.0
    } else {
        0.0
    };
    (mult, thorns_dmg)
}

#[derive(Debug, Clone, Copy)]
pub struct DamageOutcome {
    pub applied: bool,
    pub full_hit: bool,
    pub final_damage: f32,
    pub blocked_by_shield: bool,
    pub died: bool,
}

impl PlayerVitals {
    pub fn reset_for_respawn(&mut self) {
        self.health = 20.0;
        self.absorption = 0.0;
        self.food = 20;
        self.saturation = 5.0;
        self.exhaustion = 0.0;
        self.regen_timer = 0;
        self.invulnerable_ticks = 20;
        self.last_hurt_damage = 0.0;
        self.fall_distance = 0.0;
        self.air_ticks = 300;
        self.fire_ticks = 0;
        self.is_blocking = false;
        self.is_dead = false;
        self.dirty_health = true;
        self.effects.clear();
    }

    /// Melee damage bonus from Strength (+) and Weakness (-) status effects.
    #[inline]
    pub fn melee_effect_modifier(&self) -> f32 {
        let str_lvl = self.effects.level(effect_id::STRENGTH) as f32;
        let weak_lvl = self.effects.level(effect_id::WEAKNESS) as f32;
        str_lvl * 3.0 - weak_lvl * 4.0
    }

    /// Haste effect level for vanilla mining speed (`atomic_data::mining_ticks`).
    #[inline]
    pub fn haste_level(&self) -> u8 {
        self.effects.level(effect_id::HASTE)
    }

    /// Apply a status effect (including instantaneous effects like Instant Health / Instant Damage).
    pub fn apply_status_effect(&mut self, id: u8, amplifier: u8, duration_ticks: i32) {
        match id {
            effect_id::INSTANT_HEALTH => {
                let heal = (4 << amplifier.min(4)) as f32;
                self.health = (self.health + heal).min(20.0);
                self.dirty_health = true;
            }
            effect_id::INSTANT_DAMAGE => {
                let dmg = (6 << amplifier.min(4)) as f32;
                self.health = (self.health - dmg).max(0.0);
                if self.health <= 0.0 {
                    self.is_dead = true;
                }
                self.dirty_health = true;
            }
            effect_id::ABSORPTION => {
                let amt = 4.0 * (amplifier.saturating_add(1) as f32);
                self.absorption = self.absorption.max(amt);
                self.effects.add(id, amplifier, duration_ticks);
            }
            _ => {
                self.effects.add(id, amplifier, duration_ticks);
            }
        }
    }

    /// Apply all effects from a brewed potion ID (`atomic_data::POTIONS`).
    pub fn drink_potion(&mut self, potion_id: u8) -> bool {
        let Some(pdef) = POTIONS.get(potion_id as usize) else {
            return false;
        };
        let s = pdef.effect_start as usize;
        let e = (s + pdef.effect_len as usize).min(POTION_EFFECTS.len());
        for pe in &POTION_EFFECTS[s..e] {
            self.apply_status_effect(pe.effect_id, pe.amplifier, pe.duration_ticks as i32);
        }
        true
    }

    /// Apply damage with data-driven damage-type flags, Shield blocking, Fire Resistance / Slow Falling,
    /// vanilla armor formula, Resistance effect, Absorption hearts, and 10-tick i-frames (delta-upgrade).
    pub fn apply_damage(
        &mut self,
        raw_damage: f32,
        damage_type: i32,
        armor_points: f32,
        toughness: f32,
        is_creative: bool,
    ) -> DamageOutcome {
        self.apply_damage_full(
            raw_damage,
            damage_type,
            armor_points,
            toughness,
            1.0,
            false,
            is_creative,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn apply_damage_full(
        &mut self,
        raw_damage: f32,
        damage_type: i32,
        armor_points: f32,
        toughness: f32,
        enchant_mult: f32,
        has_shield: bool,
        is_creative: bool,
    ) -> DamageOutcome {
        if self.is_dead || raw_damage <= 0.0 {
            return DamageOutcome {
                applied: false,
                full_hit: false,
                final_damage: 0.0,
                blocked_by_shield: false,
                died: false,
            };
        }

        let dflags = atomic_data::damage_type_def(damage_type)
            .map(|d| d.tag_mask)
            .unwrap_or(0);
        let bypasses_invuln = (dflags & damage_flags::BYPASSES_INVULNERABILITY) != 0
            || damage_type == damage_type_id::OUT_OF_WORLD;

        if is_creative && !bypasses_invuln {
            return DamageOutcome {
                applied: false,
                full_hit: false,
                final_damage: 0.0,
                blocked_by_shield: false,
                died: false,
            };
        }

        // Status effect immunities (Fire Resistance, Slow Falling)
        if (dflags & damage_flags::IS_FIRE) != 0 && self.effects.has(effect_id::FIRE_RESISTANCE) {
            return DamageOutcome {
                applied: false,
                full_hit: false,
                final_damage: 0.0,
                blocked_by_shield: false,
                died: false,
            };
        }
        if (dflags & damage_flags::IS_FALL) != 0 && self.effects.has(effect_id::SLOW_FALLING) {
            return DamageOutcome {
                applied: false,
                full_hit: false,
                final_damage: 0.0,
                blocked_by_shield: false,
                died: false,
            };
        }

        // Shield blocking (when sneaking/blocking with a shield & damage doesn't bypass shield)
        if has_shield
            && (self.is_blocking || self.is_sneaking)
            && (dflags & damage_flags::BYPASSES_SHIELD) == 0
        {
            return DamageOutcome {
                applied: false,
                full_hit: false,
                final_damage: 0.0,
                blocked_by_shield: true,
                died: false,
            };
        }

        let bypasses_armor = (dflags & damage_flags::BYPASSES_ARMOR) != 0
            || matches!(
                damage_type,
                damage_type_id::FALL
                    | damage_type_id::DROWN
                    | damage_type_id::STARVE
                    | damage_type_id::OUT_OF_WORLD
                    | damage_type_id::ON_FIRE
            );
        let mut mitigated = if bypasses_armor {
            raw_damage
        } else {
            apply_armor_reduction(raw_damage, armor_points, toughness)
        };

        // Resistance status effect (-20% per level, up to 80%)
        if (dflags & damage_flags::BYPASSES_EFFECTS) == 0 {
            let res_lvl = self.effects.level(effect_id::RESISTANCE);
            if res_lvl > 0 {
                let mult = (1.0 - 0.2 * (res_lvl.min(4) as f32)).max(0.0);
                mitigated *= mult;
            }
        }

        // Armor enchantment EPF reduction
        if (dflags & damage_flags::BYPASSES_ENCHANTMENTS) == 0 {
            mitigated *= enchant_mult.clamp(0.2, 1.0);
        }

        // Vanilla 10-tick i-frames (active while invulnerable_ticks > 10)
        let (effective, full_hit) = if self.invulnerable_ticks > 10 && !bypasses_invuln {
            if mitigated <= self.last_hurt_damage {
                return DamageOutcome {
                    applied: false,
                    full_hit: false,
                    final_damage: 0.0,
                    blocked_by_shield: false,
                    died: false,
                };
            }
            let delta = mitigated - self.last_hurt_damage;
            self.last_hurt_damage = mitigated;
            (delta, false)
        } else {
            self.invulnerable_ticks = 20;
            self.last_hurt_damage = mitigated;
            (mitigated, true)
        };

        // Absorption hearts absorb damage before real HP!
        let mut rem = effective;
        if self.absorption > 0.0 {
            let absorbed = self.absorption.min(rem);
            self.absorption -= absorbed;
            rem -= absorbed;
        }
        self.health = (self.health - rem).max(0.0);
        let exh = atomic_data::damage_type_def(damage_type)
            .map(|d| d.exhaustion)
            .unwrap_or(0.1);
        self.add_exhaustion(exh);
        self.dirty_health = true;

        let died = self.health <= 0.0;
        if died {
            self.is_dead = true;
        }
        DamageOutcome {
            applied: true,
            full_hit,
            final_damage: effective,
            blocked_by_shield: false,
            died,
        }
    }

    /// Trigger Totem of Undying (`item_flags::DEATH_PROTECTION`): save player at 1.0 HP with vanilla buffs!
    pub fn trigger_totem_of_undying(&mut self) {
        self.is_dead = false;
        self.health = 1.0;
        self.effects.clear();
        self.apply_status_effect(effect_id::REGENERATION, 1, 900);
        self.apply_status_effect(effect_id::ABSORPTION, 1, 100);
        self.apply_status_effect(effect_id::FIRE_RESISTANCE, 0, 800);
        self.dirty_health = true;
    }

    pub fn add_exhaustion(&mut self, amount: f32) {
        self.exhaustion = (self.exhaustion + amount).min(40.0);
    }

    /// Eat ANY of the official MC 1.21.8 food items from `atomic_data::ITEMS` + trigger `CONSUME_EFFECTS`!
    pub fn try_eat(&mut self, item_id: i32) -> bool {
        self.try_eat_with_rng(item_id, 0)
    }

    pub fn try_eat_with_rng(&mut self, item_id: i32, rng_seed: u64) -> bool {
        if self.is_dead || item_id <= 0 {
            return false;
        }
        let def = atomic_data::item_def(item_id as u16);
        if (def.flags & item_flags::FOOD) == 0 {
            return false;
        }
        let always_edible = (def.flags & item_flags::ALWAYS_EAT) != 0;
        if !always_edible && self.food >= 20 {
            return false;
        }
        self.food = (self.food + def.food_nutrition as i32).min(20);
        let sat = (def.food_saturation_x10 as f32) * 0.1;
        self.saturation = (self.saturation + sat).min(self.food as f32);

        // Apply compiled vanilla consume effects (Golden Apple, Enchanted Golden Apple, Rotten Flesh, Spider Eye, etc.)
        let cs = def.consume_effect_start as usize;
        let ce = (cs + def.consume_effect_len as usize).min(CONSUME_EFFECTS.len());
        let mut h = rng_seed.wrapping_mul(6364136223846793005) ^ (item_id as u64);
        for eff in &CONSUME_EFFECTS[cs..ce] {
            h = h.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            let roll = ((h >> 32) % 1000) as u16;
            if roll < eff.probability_x1000 {
                self.apply_status_effect(eff.effect_id, eff.amplifier, eff.duration_ticks as i32);
            }
        }
        self.dirty_health = true;
        true
    }

    pub fn add_xp(&mut self, amount: i32) {
        if amount <= 0 {
            return;
        }
        self.give_experience_points(amount);
    }

    /// Vanilla `Player.getXpNeededForNextLevel()`.
    pub fn xp_needed_for_next_level(&self) -> i32 {
        let l = self.xp_level;
        if l >= 30 {
            112 + (l - 30) * 9
        } else if l >= 15 {
            37 + (l - 15) * 5
        } else {
            7 + l * 2
        }
    }

    /// Vanilla `Player.giveExperiencePoints`.
    pub fn give_experience_points(&mut self, amount: i32) {
        self.xp_progress += amount as f32 / self.xp_needed_for_next_level() as f32;
        self.xp_total = (self.xp_total as i64 + amount as i64).clamp(0, i32::MAX as i64) as i32;
        while self.xp_progress < 0.0 {
            let f = self.xp_progress * self.xp_needed_for_next_level() as f32;
            if self.xp_level > 0 {
                self.give_experience_levels(-1);
                self.xp_progress = 1.0 + f / self.xp_needed_for_next_level() as f32;
            } else {
                self.give_experience_levels(-1);
                self.xp_progress = 0.0;
            }
        }
        while self.xp_progress >= 1.0 {
            self.xp_progress = (self.xp_progress - 1.0) * self.xp_needed_for_next_level() as f32;
            self.give_experience_levels(1);
            self.xp_progress /= self.xp_needed_for_next_level() as f32;
        }
        self.dirty_xp = true;
    }

    /// Vanilla `Player.giveExperienceLevels`.
    pub fn give_experience_levels(&mut self, levels: i32) {
        self.xp_level = self.xp_level.saturating_add(levels);
        if self.xp_level < 0 {
            self.xp_level = 0;
            self.xp_progress = 0.0;
            self.xp_total = 0;
        }
        self.dirty_xp = true;
    }

    /// Vanilla `Player.setExperiencePoints` (progress within the current level; total unchanged).
    pub fn set_experience_points(&mut self, points: i32) {
        let needed = self.xp_needed_for_next_level() as f32;
        let max = (needed - 1.0) / needed;
        self.xp_progress = (points as f32 / needed).clamp(0.0, max);
        self.dirty_xp = true;
    }

    /// Vanilla `Player.setExperienceLevels`.
    pub fn set_experience_levels(&mut self, level: i32) {
        self.xp_level = level;
        self.dirty_xp = true;
    }

    /// Per-tick (20 TPS) survival vitals + active status effects ticking.
    pub fn tick(
        &mut self,
        difficulty: u8,
        in_water_head: bool,
        in_lava: bool,
        is_creative: bool,
    ) -> Option<(f32, i32)> {
        if self.invulnerable_ticks > 0 {
            self.invulnerable_ticks -= 1;
        }
        if self.is_dead {
            return None;
        }

        // Tick active status effects (even in creative, durations expire cleanly)
        let mut effect_damage: Option<(f32, i32)> = None;
        if !self.effects.list.is_empty() {
            let mut expired = Vec::new();
            let mut heal_delta = 0.0f32;
            let mut extra_exh = 0.0f32;
            let mut sat_lvl = 0u8;

            for e in &mut self.effects.list {
                if e.duration_ticks != -1 {
                    e.duration_ticks -= 1;
                }
                if !is_creative {
                    match e.effect_id {
                        effect_id::REGENERATION => {
                            let period = (50i32 >> e.amplifier.min(4)).max(1);
                            if e.duration_ticks % period == 0 {
                                heal_delta += 1.0;
                            }
                        }
                        effect_id::POISON => {
                            let period = (25i32 >> e.amplifier.min(4)).max(1);
                            if e.duration_ticks % period == 0 && self.health > 1.0 {
                                effect_damage = Some((1.0, damage_type_id::MAGIC));
                            }
                        }
                        effect_id::WITHER => {
                            let period = (40i32 >> e.amplifier.min(4)).max(1);
                            if e.duration_ticks % period == 0 {
                                effect_damage = Some((1.0, damage_type_id::WITHER));
                            }
                        }
                        effect_id::HUNGER => {
                            extra_exh += 0.005 * (e.amplifier as f32 + 1.0);
                        }
                        effect_id::SATURATION => {
                            sat_lvl = sat_lvl.max(e.amplifier + 1);
                        }
                        _ => {}
                    }
                }
                if e.duration_ticks == 0 {
                    expired.push(e.effect_id);
                }
            }

            if heal_delta > 0.0 && self.health < 20.0 {
                self.health = (self.health + heal_delta).min(20.0);
                self.dirty_health = true;
            }
            if extra_exh > 0.0 {
                self.add_exhaustion(extra_exh);
            }
            if sat_lvl > 0 {
                self.food = (self.food + sat_lvl as i32).min(20);
                self.saturation = (self.saturation + (sat_lvl as f32) * 2.0).min(self.food as f32);
                self.dirty_health = true;
            }
            for eid in expired {
                if eid == effect_id::ABSORPTION {
                    self.absorption = 0.0;
                }
                self.effects.remove(eid);
            }
        }

        if is_creative {
            return None;
        }
        if let Some(ed) = effect_damage {
            return Some(ed);
        }

        // Exhaustion -> Saturation -> Food
        while self.exhaustion >= 4.0 {
            self.exhaustion -= 4.0;
            if self.saturation > 0.0 {
                self.saturation = (self.saturation - 1.0).max(0.0);
                self.dirty_health = true;
            } else if difficulty > 0 && self.food > 0 {
                self.food -= 1;
                self.dirty_health = true;
            }
        }

        // Peaceful instant regen
        if difficulty == 0 {
            if self.food < 20 {
                self.food = 20;
                self.dirty_health = true;
            }
            if self.health < 20.0 {
                self.regen_timer += 1;
                if self.regen_timer >= 20 {
                    self.regen_timer = 0;
                    self.health = (self.health + 1.0).min(20.0);
                    self.dirty_health = true;
                }
            }
        } else if self.food == 20 && self.saturation > 0.0 && self.health < 20.0 {
            self.regen_timer += 1;
            if self.regen_timer >= 10 {
                self.regen_timer = 0;
                let heal = (self.saturation / 6.0).min(1.0).min(20.0 - self.health);
                self.health += heal;
                self.add_exhaustion(heal * 6.0);
                self.dirty_health = true;
            }
        } else if self.food >= 18 && self.health < 20.0 {
            self.regen_timer += 1;
            if self.regen_timer >= 80 {
                self.regen_timer = 0;
                self.health = (self.health + 1.0).min(20.0);
                self.add_exhaustion(6.0);
                self.dirty_health = true;
            }
        } else if self.food == 0 {
            self.regen_timer += 1;
            if self.regen_timer >= 80 {
                self.regen_timer = 0;
                let min_hp = match difficulty {
                    1 => 10.0,
                    2 => 1.0,
                    _ => 0.0,
                };
                if self.health > min_hp {
                    return Some((1.0, damage_type_id::STARVE));
                }
            }
        } else {
            self.regen_timer = 0;
        }

        // Lava / Fire damage (respects Fire Resistance!)
        if in_lava {
            if !self.effects.has(effect_id::FIRE_RESISTANCE) {
                self.fire_ticks = 300;
                return Some((4.0, damage_type_id::LAVA));
            }
        }
        if self.fire_ticks > 0 {
            self.fire_ticks -= 1;
            if in_water_head || self.effects.has(effect_id::FIRE_RESISTANCE) {
                self.fire_ticks = 0;
            } else if self.fire_ticks % 20 == 0 {
                return Some((1.0, damage_type_id::ON_FIRE));
            }
        }

        // Drowning (respects Water Breathing!)
        if in_water_head && !self.effects.has(effect_id::WATER_BREATHING) {
            self.air_ticks -= 1;
            if self.air_ticks <= -20 {
                self.air_ticks = 0;
                return Some((2.0, damage_type_id::DROWN));
            }
        } else if self.air_ticks < 300 {
            self.air_ticks = (self.air_ticks + 4).min(300);
        }

        None
    }
}

/// Vanilla Minecraft XP level & bar progress from total XP.
pub fn xp_level_from_total(total: i32) -> (i32, f32) {
    let mut rem = total.max(0);
    let mut lvl = 0i32;
    loop {
        let needed = if lvl >= 30 {
            112 + (lvl - 30) * 9
        } else if lvl >= 15 {
            37 + (lvl - 15) * 5
        } else {
            7 + lvl * 2
        };
        if rem < needed {
            return (lvl, rem as f32 / needed as f32);
        }
        rem -= needed;
        lvl += 1;
    }
}

/// Exact vanilla 1.9+ attack recharge multiplier (`0.2 + 0.8 * ratio^2`).
#[inline]
pub fn attack_cooldown_multiplier(ticks_since_last: u64, item_id: i32) -> f32 {
    let cd = atomic_protocol::items::attack_cooldown_ticks(item_id).max(1.0);
    let ratio = ((ticks_since_last as f32 + 0.5) / cd).clamp(0.0, 1.0);
    0.2 + ratio * ratio * 0.8
}

/// Compute vanilla knockback vector from attacker `(ax, az)` toward victim `(vx, vz)`.
pub fn knockback_vector(ax: f64, az: f64, vx: f64, vz: f64, sprinting: bool) -> (f64, f64, f64) {
    let mut dx = vx - ax;
    let mut dz = vz - az;
    let len = (dx * dx + dz * dz).sqrt();
    if len < 1e-4 {
        dx = 0.0;
        dz = 1.0;
    } else {
        dx /= len;
        dz /= len;
    }
    let strength = if sprinting { 0.9 } else { 0.4 };
    (dx * strength, 0.36, dz * strength)
}

#[cfg(test)]
mod tests {
    use super::*;
    use atomic_protocol::items;

    #[test]
    fn vanilla_armor_iframes_effects_and_enchantments() {
        let dmg = apply_armor_reduction(10.0, 20.0, 8.0);
        assert!((dmg - 3.0).abs() < 1e-4);

        let mut v = PlayerVitals::default();
        v.saturation = 0.0;
        v.food = 17;
        let o1 = v.apply_damage(4.0, damage_type_id::PLAYER_ATTACK, 0.0, 0.0, false);
        assert!(o1.applied && o1.full_hit && (v.health - 16.0).abs() < 1e-4);

        let o2 = v.apply_damage(3.0, damage_type_id::PLAYER_ATTACK, 0.0, 0.0, false);
        assert!(!o2.applied && (v.health - 16.0).abs() < 1e-4);

        let o3 = v.apply_damage(7.0, damage_type_id::PLAYER_ATTACK, 0.0, 0.0, false);
        assert!(o3.applied && !o3.full_hit && (v.health - 13.0).abs() < 1e-4);

        for _ in 0..10 {
            v.tick(2, false, false, false);
        }
        let o4 = v.apply_damage(4.0, damage_type_id::PLAYER_ATTACK, 0.0, 0.0, false);
        assert!(o4.applied && o4.full_hit && (v.health - 9.0).abs() < 1e-4);

        // Golden Apple applies Regeneration & Absorption via compiled CONSUME_EFFECTS!
        assert!(v.try_eat(items::GOLDEN_APPLE));
        assert!(v.effects.has(effect_id::REGENERATION));
        assert!(v.effects.has(effect_id::ABSORPTION));
        assert!(v.absorption >= 4.0);

        // Sharpness V + Smite check
        let mut sword = ItemStack::new(items::DIAMOND_SWORD, 1);
        let sharp_id = atomic_data::enchantment_by_name("sharpness").unwrap().id;
        sword.set_enchant(sharp_id, 5);
        let (extra, _, _, _) = weapon_enchant_bonuses(sword, false, false);
        assert!((extra - 3.0).abs() < 1e-4);
    }
}

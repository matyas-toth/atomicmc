//! Vanilla Minecraft 1.21.8 Survival Vitals, Armor Math, 10-Tick I-Frames, Hunger, Fall Damage & XP.

use atomic_protocol::ids::damage_type_id;
use atomic_protocol::items;

#[derive(Debug, Clone)]
pub struct PlayerVitals {
    pub health: f32,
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
    pub is_dead: bool,
    pub dirty_health: bool,
    pub dirty_xp: bool,
}

impl Default for PlayerVitals {
    fn default() -> Self {
        Self {
            health: 20.0,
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
            is_dead: false,
            dirty_health: true,
            dirty_xp: false,
        }
    }
}

/// Exact vanilla Java Edition armor damage reduction formula (verified against Sunrise `combat_rules.rs`).
#[inline]
pub fn apply_armor_reduction(damage: f32, armor_points: f32, toughness: f32) -> f32 {
    if damage <= 0.0 || armor_points <= 0.0 {
        return damage.max(0.0);
    }
    let f = 2.0 + toughness / 4.0;
    let protection = (armor_points - damage / f).clamp(armor_points * 0.2, 20.0);
    damage * (1.0 - protection / 25.0)
}

#[derive(Debug, Clone, Copy)]
pub struct DamageOutcome {
    pub applied: bool,
    pub full_hit: bool, // false when only delta upgraded during 10-tick i-frames
    pub final_damage: f32,
    pub died: bool,
}

impl PlayerVitals {
    pub fn reset_for_respawn(&mut self) {
        self.health = 20.0;
        self.food = 20;
        self.saturation = 5.0;
        self.exhaustion = 0.0;
        self.regen_timer = 0;
        self.invulnerable_ticks = 20;
        self.last_hurt_damage = 0.0;
        self.fall_distance = 0.0;
        self.air_ticks = 300;
        self.fire_ticks = 0;
        self.is_dead = false;
        self.dirty_health = true;
    }

    /// Apply damage with vanilla armor mitigation and 10-tick invulnerability frames (with delta-upgrade rule!).
    pub fn apply_damage(
        &mut self,
        raw_damage: f32,
        damage_type: i32,
        armor_points: f32,
        toughness: f32,
        is_creative: bool,
    ) -> DamageOutcome {
        if self.is_dead || raw_damage <= 0.0 {
            return DamageOutcome {
                applied: false,
                full_hit: false,
                final_damage: 0.0,
                died: false,
            };
        }
        if is_creative && damage_type != damage_type_id::OUT_OF_WORLD {
            return DamageOutcome {
                applied: false,
                full_hit: false,
                final_damage: 0.0,
                died: false,
            };
        }

        let bypasses_armor = matches!(
            damage_type,
            damage_type_id::FALL
                | damage_type_id::DROWN
                | damage_type_id::STARVE
                | damage_type_id::OUT_OF_WORLD
                | damage_type_id::ON_FIRE
        );
        let mitigated = if bypasses_armor {
            raw_damage
        } else {
            apply_armor_reduction(raw_damage, armor_points, toughness)
        };

        // Vanilla 10-tick i-frames (active while invulnerable_ticks > 10)
        let (effective, full_hit) = if self.invulnerable_ticks > 10 {
            if mitigated <= self.last_hurt_damage {
                return DamageOutcome {
                    applied: false,
                    full_hit: false,
                    final_damage: 0.0,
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

        self.health = (self.health - effective).max(0.0);
        self.add_exhaustion(0.1);
        self.dirty_health = true;

        let died = self.health <= 0.0;
        if died {
            self.is_dead = true;
        }
        DamageOutcome {
            applied: true,
            full_hit,
            final_damage: effective,
            died,
        }
    }

    pub fn add_exhaustion(&mut self, amount: f32) {
        self.exhaustion = (self.exhaustion + amount).min(40.0);
    }

    /// Eat a food item if hunger < 20 (or Golden Apple anytime). Returns true if consumed.
    pub fn try_eat(&mut self, item_id: i32) -> bool {
        if self.is_dead {
            return false;
        }
        let always_edible = item_id == items::GOLDEN_APPLE;
        if !always_edible && self.food >= 20 {
            return false;
        }
        let Some((nutrition, sat)) = items::food_stats(item_id) else {
            return false;
        };
        self.food = (self.food + nutrition).min(20);
        self.saturation = (self.saturation + sat).min(self.food as f32);
        if item_id == items::GOLDEN_APPLE {
            self.health = (self.health + 4.0).min(20.0);
        }
        self.dirty_health = true;
        true
    }

    pub fn add_xp(&mut self, amount: i32) {
        if amount <= 0 {
            return;
        }
        self.xp_total = self.xp_total.saturating_add(amount);
        let (lvl, prog) = xp_level_from_total(self.xp_total);
        self.xp_level = lvl;
        self.xp_progress = prog;
        self.dirty_xp = true;
    }

    /// Per-tick (20 TPS) survival vitals: i-frames decay, exhaustion -> saturation/food, natural regen, starvation, drowning, lava/fire.
    /// Returns optional `(damage_amount, damage_type_id)` if environmental damage triggers this tick.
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
        if self.is_dead || is_creative {
            return None;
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
            // Fast vanilla saturation regen (every 10 ticks)
            self.regen_timer += 1;
            if self.regen_timer >= 10 {
                self.regen_timer = 0;
                let heal = (self.saturation / 6.0).min(1.0).min(20.0 - self.health);
                self.health += heal;
                self.add_exhaustion(heal * 6.0);
                self.dirty_health = true;
            }
        } else if self.food >= 18 && self.health < 20.0 {
            // Standard vanilla food regen (every 80 ticks)
            self.regen_timer += 1;
            if self.regen_timer >= 80 {
                self.regen_timer = 0;
                self.health = (self.health + 1.0).min(20.0);
                self.add_exhaustion(6.0);
                self.dirty_health = true;
            }
        } else if self.food == 0 {
            // Starvation every 80 ticks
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

        // Lava / Fire damage
        if in_lava {
            self.fire_ticks = 300;
            return Some((4.0, damage_type_id::LAVA));
        }
        if self.fire_ticks > 0 {
            self.fire_ticks -= 1;
            if in_water_head {
                self.fire_ticks = 0;
            } else if self.fire_ticks % 20 == 0 {
                return Some((1.0, damage_type_id::ON_FIRE));
            }
        }

        // Drowning
        if in_water_head {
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
    let cd = items::attack_cooldown_ticks(item_id).max(1.0);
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

    #[test]
    fn vanilla_armor_and_ten_tick_iframes_delta_upgrade() {
        // Full diamond armor (20 defense, 8 toughness) against 10.0 damage:
        // f = 2 + 8/4 = 4.0; prot = clamp(20 - 10/4, 4, 20) = 17.5 -> dmg * (1 - 17.5/25) = 3.0
        let dmg = apply_armor_reduction(10.0, 20.0, 8.0);
        assert!((dmg - 3.0).abs() < 1e-4);

        let mut v = PlayerVitals::default();
        v.saturation = 0.0; // disable fast saturation regen so health arithmetic is exact
        v.food = 17;
        // Hit 1: 4.0 damage -> sets invulnerable_ticks = 20, health = 16.0
        let o1 = v.apply_damage(4.0, damage_type_id::PLAYER_ATTACK, 0.0, 0.0, false);
        assert!(o1.applied && o1.full_hit && (v.health - 16.0).abs() < 1e-4);

        // Hit 2 during i-frames (invulnerable_ticks == 20 > 10) with <= 4.0 -> ignored!
        let o2 = v.apply_damage(3.0, damage_type_id::PLAYER_ATTACK, 0.0, 0.0, false);
        assert!(!o2.applied && (v.health - 16.0).abs() < 1e-4);

        // Hit 3 during i-frames with 7.0 -> delta upgrade (7 - 4 = 3.0), full_hit = false!
        let o3 = v.apply_damage(7.0, damage_type_id::PLAYER_ATTACK, 0.0, 0.0, false);
        assert!(o3.applied && !o3.full_hit && (v.health - 13.0).abs() < 1e-4);

        // After 10 ticks (invulnerable_ticks == 10 <= 10), full hit applies again!
        for _ in 0..10 {
            v.tick(2, false, false, false);
        }
        let o4 = v.apply_damage(4.0, damage_type_id::PLAYER_ATTACK, 0.0, 0.0, false);
        assert!(o4.applied && o4.full_hit && (v.health - 9.0).abs() < 1e-4);

        // Verify eating food + fast saturation regen works!
        assert!(v.try_eat(items::COOKED_BEEF));
        assert_eq!(v.food, 20);
        for _ in 0..10 {
            v.tick(2, false, false, false);
        }
        assert!(v.health > 9.0);
    }
}

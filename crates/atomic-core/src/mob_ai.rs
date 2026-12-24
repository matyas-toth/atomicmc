//! Data-Driven Compositional Mob AI Engine covering ALL 151 Minecraft 1.21.8 entity types.
//!
//! Zero hardcoded `MobKind` enum or per-mob match bloat: every mob reads its immutable attributes,
//! `entity_flags`, compositional `goal_flags`, `SpecialHook`, `breed_tag`, and compiled loot table
//! directly from `atomic_data::ENTITY_TYPES` in `.rodata` (0 bytes/tenant RAM).

use atomic_data::{entity_flags, goal_flags, EntityTypeDef, SpecialHook};
use atomic_protocol::items::ItemStack;
use atomic_protocol::types::BlockPos;
use atomic_world::blocks;
use atomic_world::overlay::TenantWorld;
use atomic_world::Dimension;
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AiGoal {
    Idle,
    Wander,
    PanicFlee { ticks_left: u16 },
    TemptFollow { target_eid: i32 },
    ChasePlayer { target_eid: i32 },
    ChaseMob { target_eid: i32 },
}

/// Compact extra runtime state only for entities with genuinely unique stateful mechanics.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MobExtra {
    None,
    Creeper { fuse: u8 },
    Slime { size: u8 },
    Sheep { sheared: bool },
    Warden { sonic_cd: u8 },
    Enderman { tp_cd: u8 },
    Tamed { owner_eid: i32 },
    Saddled { owner_eid: Option<i32>, rider_eid: Option<i32> },
    Dragon { phase: u8, phase_ticks: u16 },
    Villager { profession: u8, level: u8, xp: u16 },
}

/// Rarely-set vanilla entity data (custom name, scoreboard tags, NBT flags).
/// Boxed behind an `Option` so ordinary mobs pay a single null pointer.
#[derive(Debug, Clone, Default)]
pub struct MobExt {
    pub custom_name: Option<String>,
    pub custom_name_visible: bool,
    pub tags: Vec<String>,
    pub no_ai: bool,
    pub persistence_required: bool,
    pub silent: bool,
    pub invulnerable: bool,
    pub no_gravity: bool,
    pub glowing: bool,
    pub attributes: Vec<crate::vanilla::attributes::AttrOverride>,
    /// Vanilla `lastHurt` (damage of the last hit inside the invulnerability window).
    pub last_hurt: f32,
    pub effects: crate::combat::ActiveEffects,
}

pub struct WorldMob {
    pub entity_id: i32,
    pub uuid: Uuid,
    pub entity_type_id: u16,
    pub dimension: Dimension,
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub yaw: f32,
    pub vx: f64,
    pub vy: f64,
    pub vz: f64,
    pub health: f32,
    pub invulnerable_ticks: u8,
    pub attack_cooldown: u8,
    pub fire_ticks: u16,
    pub anger_ticks: u16,
    pub anger_target: Option<i32>,
    pub love_ticks: u16,
    pub is_baby: bool,
    pub move_timer: u16,
    pub goal: AiGoal,
    pub extra: MobExtra,
    /// Bounded A* obstacle-avoidance waypoint cache (empty when idle -> 0 heap bytes!).
    pub path: Vec<BlockPos>,
    pub path_cooldown: u8,
    pub ext: Option<Box<MobExt>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VehicleKind {
    Boat,
    Minecart,
    ChestMinecart,
    HopperMinecart,
}

pub struct VehicleEntity {
    pub entity_id: i32,
    pub uuid: Uuid,
    pub entity_type_id: u16,
    pub kind: VehicleKind,
    pub dimension: Dimension,
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub yaw: f32,
    pub pitch: f32,
    pub vx: f64,
    pub vy: f64,
    pub vz: f64,
    pub passenger_eid: Option<i32>,
    /// Lazy 27-slot mobile container for ChestMinecart & HopperMinecart (0 heap bytes for Boat/Minecart!).
    pub container: Option<Box<[ItemStack; 27]>>,
    pub phys: crate::vanilla::vehicle::VehiclePhys,
}

impl WorldMob {
    pub fn new(
        entity_id: i32,
        uuid: Uuid,
        entity_type_id: u16,
        dim: Dimension,
        x: f64,
        y: f64,
        z: f64,
    ) -> Self {
        let def = atomic_data::entity_def(entity_type_id);
        // Spawn health = vanilla default `max_health` attribute of the type (runtime-dumped supplier).
        let mh_attr = crate::vanilla::attributes::attr::MAX_HEALTH;
        let holder = crate::vanilla::attributes::AttrHolder::Mob(entity_type_id);
        let max_hp = if crate::vanilla::attributes::has_attribute(holder, mh_attr) {
            crate::vanilla::attributes::default_base(holder, mh_attr) as f32
        } else {
            def.map(|d| d.max_health).unwrap_or(20.0).max(1.0)
        };
        let extra = match def.map(|d| d.special_hook).unwrap_or(SpecialHook::None) {
            SpecialHook::Creeper => MobExtra::Creeper { fuse: 0 },
            SpecialHook::Slime | SpecialHook::MagmaCube => MobExtra::Slime { size: 2 },
            SpecialHook::Sheep => MobExtra::Sheep { sheared: false },
            SpecialHook::Warden => MobExtra::Warden { sonic_cd: 0 },
            SpecialHook::Enderman => MobExtra::Enderman { tp_cd: 0 },
            SpecialHook::EnderDragon => MobExtra::Dragon { phase: 0, phase_ticks: 160 },
            SpecialHook::Villager => MobExtra::Villager { profession: 0, level: 1, xp: 0 },
            _ => MobExtra::None,
        };
        Self {
            entity_id,
            uuid,
            entity_type_id,
            dimension: dim,
            x,
            y,
            z,
            yaw: 0.0,
            vx: 0.0,
            vy: 0.0,
            vz: 0.0,
            health: max_hp,
            invulnerable_ticks: 0,
            attack_cooldown: 0,
            fire_ticks: 0,
            anger_ticks: 0,
            anger_target: None,
            love_ticks: 0,
            is_baby: false,
            move_timer: 20,
            goal: AiGoal::Idle,
            extra,
            path: Vec::new(),
            path_cooldown: 0,
            ext: None,
        }
    }

    #[inline]
    pub fn custom_name(&self) -> Option<&str> {
        self.ext.as_ref().and_then(|e| e.custom_name.as_deref())
    }

    #[inline]
    pub fn tags(&self) -> &[String] {
        self.ext.as_ref().map(|e| e.tags.as_slice()).unwrap_or(&[])
    }

    #[inline]
    pub fn no_ai(&self) -> bool {
        self.ext.as_ref().is_some_and(|e| e.no_ai)
    }

    #[inline]
    pub fn ext_mut(&mut self) -> &mut MobExt {
        self.ext.get_or_insert_with(Default::default)
    }

    pub fn new_slime_child(
        entity_id: i32,
        uuid: Uuid,
        entity_type_id: u16,
        dim: Dimension,
        x: f64,
        y: f64,
        z: f64,
        size: u8,
    ) -> Self {
        let mut m = Self::new(entity_id, uuid, entity_type_id, dim, x, y, z);
        m.extra = MobExtra::Slime { size };
        m.health = (size as f32 * size as f32).max(1.0);
        m
    }

    #[inline]
    pub fn entity_type(&self) -> i32 {
        self.entity_type_id as i32
    }

    #[inline]
    pub fn def(&self) -> &'static EntityTypeDef {
        atomic_data::entity_def(self.entity_type_id)
            .unwrap_or(&atomic_data::ENTITY_TYPES[0])
    }

    #[inline]
    pub fn is_hostile(&self) -> bool {
        (self.def().flags & entity_flags::HOSTILE) != 0
    }

    #[inline]
    pub fn is_neutral(&self) -> bool {
        (self.def().flags & entity_flags::NEUTRAL) != 0
    }

    #[inline]
    pub fn is_undead(&self) -> bool {
        (self.def().flags & entity_flags::UNDEAD) != 0
    }

    #[inline]
    pub fn is_arthropod(&self) -> bool {
        (self.def().flags & entity_flags::ARTHROPOD) != 0
    }

    #[inline]
    pub fn max_health(&self) -> f32 {
        match self.extra {
            MobExtra::Slime { size } => (size as f32 * size as f32).max(1.0),
            _ => self.def().max_health.max(1.0),
        }
    }

    /// Vanilla difficulty-scaled melee attack damage derived directly from `EntityTypeDef`.
    #[inline]
    pub fn melee_damage(&self, difficulty: u8) -> f32 {
        if difficulty == 0 {
            return 0.0;
        }
        let base = match self.extra {
            MobExtra::Slime { size } => size as f32,
            _ => self.def().attack_damage,
        };
        if base <= 0.0 {
            return 0.0;
        }
        match difficulty {
            1 => (base * 0.5 + 1.0).min(base),
            2 => base,
            _ => base * 1.5,
        }
    }

    /// Per-2-tick step speed scaled from vanilla `movement_speed` attribute.
    #[inline]
    pub fn step_speed(&self) -> f64 {
        let base = self.def().move_speed as f64;
        // Vanilla movement_speed is ~0.20..0.35 -> map to blocks per 2-tick AI step
        (base * 0.72).clamp(0.10, 0.38)
    }

    /// React to taking damage (compositional trait dispatch: panic flee, neutral anger, Enderman teleport).
    pub fn on_damaged(&mut self, attacker_eid: Option<i32>, rng_seed: u64) {
        let def = self.def();
        if (def.goals & goal_flags::ENDERMAN_TELEPORT) != 0 {
            // Enderman teleports up to 8 blocks away when hurt!
            let h = rng_seed.wrapping_mul(6364136223846793005) ^ (self.entity_id as u64);
            let angle = ((h & 0xFF) as f64 / 256.0) * std::f64::consts::TAU;
            let dist = 4.0 + ((h >> 8) % 5) as f64;
            self.x += angle.cos() * dist;
            self.z += angle.sin() * dist;
        }
        if let Some(aid) = attacker_eid {
            if (def.flags & entity_flags::HOSTILE) != 0
                || (def.goals & goal_flags::NEUTRAL_ANGER) != 0
                || (def.goals & goal_flags::IRON_GOLEM_DEFEND) != 0
            {
                self.anger_ticks = 600;
                self.anger_target = Some(aid);
                self.goal = AiGoal::ChasePlayer { target_eid: aid };
                return;
            }
        }
        if (def.goals & goal_flags::PANIC_FLEE) != 0 {
            self.goal = AiGoal::PanicFlee { ticks_left: 60 };
        }
    }

    /// Evaluate compiled vanilla entity loot table + XP reward.
    pub fn roll_death_drops(
        &self,
        killed_by_player: bool,
        looting_level: u8,
        rng_seed: u64,
    ) -> (Vec<ItemStack>, i32) {
        let raw = atomic_data::roll_entity_loot(
            self.entity_type_id,
            killed_by_player,
            self.fire_ticks > 0,
            looting_level,
            rng_seed,
        );
        let drops = raw
            .into_iter()
            .map(|(id, cnt)| ItemStack::new(id as i32, cnt))
            .collect();
        let xp = if killed_by_player {
            self.def().xp_reward as i32
        } else {
            0
        };
        (drops, xp)
    }

    /// Whether a given held item tempts / feeds this mob (2-instruction `ITEM_TAGS` lookup!).
    #[inline]
    pub fn is_tempted_by(&self, item_id: i32) -> bool {
        let tag = self.def().breed_tag;
        tag != u16::MAX && item_id > 0 && atomic_data::item_has_tag(tag, item_id as u16)
    }
}

/// Snapshot of a player for lock-free compositional AI evaluation.
#[derive(Debug, Clone, Copy)]
pub struct AiPlayerTarget {
    pub entity_id: i32,
    pub dimension: Dimension,
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub held_item_id: i32,
    pub valid_survival: bool,
}

/// Action emitted by a single compositional AI step (executed cleanly by TenantRuntime).
#[derive(Debug, Clone)]
pub enum MobStepEvent {
    HurtAnim { entity_id: i32, dim: Dimension },
    MeleePlayer { mob_eid: i32, player_eid: i32, damage: f32, kb: (f64, f64, f64) },
    RangedShot { mob_eid: i32, dim: Dimension, x: f64, y: f64, z: f64, vx: f64, vy: f64, vz: f64, damage: f32 },
    WitherSkullShot { mob_eid: i32, dim: Dimension, x: f64, y: f64, z: f64, vx: f64, vy: f64, vz: f64, blue: bool },
    WindChargeShot { mob_eid: i32, dim: Dimension, x: f64, y: f64, z: f64, vx: f64, vy: f64, vz: f64 },
    DragonBreath { dim: Dimension, x: f64, y: f64, z: f64 },
    CreeperExplode { mob_idx: usize, dim: Dimension, pos: BlockPos },
    WardenSonicBoom { mob_eid: i32, player_eid: i32, damage: f32 },
    DiedNatural { mob_idx: usize },
}

/// Execute one compositional AI tick (runs at 10 Hz / every 2 ticks) for a single mob using its
/// `EntityTypeDef` flags, goals, and `SpecialHook`. Zero per-mob match-statement bloat!
#[allow(clippy::too_many_arguments)]
pub fn step_mob_compositional(
    mob_idx: usize,
    mob: &mut WorldMob,
    players: &[AiPlayerTarget],
    difficulty: u8,
    is_night: bool,
    global_tick: u64,
    seed: u64,
    in_water: bool,
    sky_exposed: bool,
    events: &mut Vec<MobStepEvent>,
) -> bool {
    let def = mob.def();
    let flags = def.flags;
    let goals = def.goals;

    if mob.attack_cooldown > 0 {
        mob.attack_cooldown = mob.attack_cooldown.saturating_sub(2);
    }
    if mob.anger_ticks > 0 {
        mob.anger_ticks = mob.anger_ticks.saturating_sub(2);
        if mob.anger_ticks == 0 {
            mob.anger_target = None;
        }
    }
    if mob.love_ticks > 0 {
        mob.love_ticks = mob.love_ticks.saturating_sub(2);
    }

    // Fire (Entity.baseTick) and daylight ignition (Mob.isSunBurnTick) run every tick for all
    // mobs in `TenantRuntime::mob_base_tick_locked`.
    let _ = (is_night, sky_exposed);

    // 3. Environmental trait: Water sensitivity (Enderman, Blaze, Snow Golem, Strider)
    if in_water && (flags & entity_flags::WATER_SENSITIVE) != 0 && global_tick % 20 == 0 {
        mob.health -= 1.0;
        events.push(MobStepEvent::HurtAnim {
            entity_id: mob.entity_id,
            dim: mob.dimension,
        });
        if (goals & goal_flags::ENDERMAN_TELEPORT) != 0 {
            mob.on_damaged(None, global_tick ^ seed);
        }
        if mob.health <= 0.0 {
            events.push(MobStepEvent::DiedNatural { mob_idx });
            return false;
        }
    }

    // 4. Aggressive / Neutral-Angered Target Acquisition
    let wants_hostile_target = ((flags & entity_flags::HOSTILE) != 0 && difficulty > 0)
        || (mob.anger_ticks > 0 && mob.anger_target.is_some());
    let follow_r = (def.follow_range as f64).clamp(12.0, 40.0);
    let follow_r2 = follow_r * follow_r;

    if wants_hostile_target {
        let mut best: Option<(i32, f64, f64, f64, f64)> = None;
        for pt in players {
            if !pt.valid_survival || pt.dimension != mob.dimension {
                continue;
            }
            if (flags & entity_flags::HOSTILE) == 0 && mob.anger_target != Some(pt.entity_id) {
                continue;
            }
            let d2 = (pt.x - mob.x).powi(2) + (pt.y - mob.y).powi(2) + (pt.z - mob.z).powi(2);
            if d2 <= follow_r2 && best.map(|b| d2 < b.4).unwrap_or(true) {
                best = Some((pt.entity_id, pt.x, pt.y, pt.z, d2));
            }
        }

        if let Some((pid, px, py, pz, d2)) = best {
            mob.goal = AiGoal::ChasePlayer { target_eid: pid };
            let dx = px - mob.x;
            let dz = pz - mob.z;
            let dist = (dx * dx + dz * dz).sqrt().max(1e-4);
            mob.yaw = (-dx).atan2(dz).to_degrees() as f32;

            // Compositional Attack Behaviors:
            // A. Creeper swell & explode
            if (goals & goal_flags::SWELL_EXPLODE) != 0 {
                if let MobExtra::Creeper { fuse } = &mut mob.extra {
                    if d2 <= 10.24 {
                        *fuse = fuse.saturating_add(2);
                        if *fuse >= 30 {
                            events.push(MobStepEvent::CreeperExplode {
                                mob_idx,
                                dim: mob.dimension,
                                pos: BlockPos::new(
                                    mob.x.floor() as i32,
                                    mob.y.floor() as i32,
                                    mob.z.floor() as i32,
                                ),
                            });
                            return false;
                        }
                    } else {
                        *fuse = fuse.saturating_sub(2);
                    }
                }
            }
            // B. Warden Sonic Boom (bypasses walls & armor, 15-block range)
            else if (goals & goal_flags::SONIC_BOOM) != 0 && d2 > 9.0 && d2 <= 225.0 {
                if let MobExtra::Warden { sonic_cd } = &mut mob.extra {
                    if *sonic_cd == 0 {
                        *sonic_cd = 60;
                        events.push(MobStepEvent::WardenSonicBoom {
                            mob_eid: mob.entity_id,
                            player_eid: pid,
                            damage: if difficulty >= 3 { 15.0 } else { 10.0 },
                        });
                    } else {
                        *sonic_cd = sonic_cd.saturating_sub(2);
                    }
                }
            }
            // C. Ranged Combat (Bow / Crossbow / Trident / Fireball / Wind / Boss Wither)
            else if (goals
                & (goal_flags::RANGED_BOW
                    | goal_flags::RANGED_CROSSBOW
                    | goal_flags::RANGED_TRIDENT
                    | goal_flags::RANGED_FIREBALL
                    | goal_flags::RANGED_WIND
                    | goal_flags::BOSS_WITHER))
                != 0
                && d2 <= 256.0
                && mob.attack_cooldown == 0
            {
                let (cd, spd, dmg) = if (goals & goal_flags::RANGED_FIREBALL) != 0 {
                    (48, 1.3, 5.0)
                } else if (goals & goal_flags::BOSS_WITHER) != 0 {
                    (32, 1.5, 8.0)
                } else if (goals & goal_flags::RANGED_TRIDENT) != 0 {
                    (40, 1.6, 8.0)
                } else if (goals & goal_flags::RANGED_WIND) != 0 {
                    (36, 1.5, 2.0)
                } else {
                    (40, 1.6, 4.0)
                };
                mob.attack_cooldown = cd;
                let vx = (dx / dist) * spd;
                let vz = (dz / dist) * spd;
                let vy = ((py + 1.0 - (mob.y + def.eye_height as f64)) / dist) * spd + 0.10;
                if (goals & goal_flags::BOSS_WITHER) != 0 {
                    events.push(MobStepEvent::WitherSkullShot {
                        mob_eid: mob.entity_id,
                        dim: mob.dimension,
                        x: mob.x,
                        y: mob.y + def.eye_height as f64,
                        z: mob.z,
                        vx,
                        vy,
                        vz,
                        blue: (global_tick % 128) == 0,
                    });
                } else if (goals & goal_flags::RANGED_WIND) != 0 {
                    events.push(MobStepEvent::WindChargeShot {
                        mob_eid: mob.entity_id,
                        dim: mob.dimension,
                        x: mob.x,
                        y: mob.y + def.eye_height as f64,
                        z: mob.z,
                        vx,
                        vy,
                        vz,
                    });
                } else {
                    events.push(MobStepEvent::RangedShot {
                        mob_eid: mob.entity_id,
                        dim: mob.dimension,
                        x: mob.x,
                        y: mob.y + def.eye_height as f64,
                        z: mob.z,
                        vx,
                        vy,
                        vz,
                        damage: dmg,
                    });
                }
            }
            // C2. Ender Dragon multi-phase controller (0=Circling, 1=Strafing, 2=Perching at End Fountain + Dragon Breath!)
            if let MobExtra::Dragon { phase, phase_ticks } = &mut mob.extra {
                *phase_ticks = phase_ticks.saturating_sub(2);
                if *phase_ticks == 0 {
                    *phase = (*phase + 1) % 3;
                    *phase_ticks = match *phase {
                        0 => 160,
                        1 => 100,
                        _ => 120,
                    };
                }
                match *phase {
                    0 => {
                        let a = (global_tick as f64 * 0.04) % std::f64::consts::TAU;
                        let tx = a.cos() * 28.0;
                        let tz = a.sin() * 28.0;
                        mob.vx = ((tx - mob.x) * 0.08).clamp(-0.6, 0.6);
                        mob.vz = ((tz - mob.z) * 0.08).clamp(-0.6, 0.6);
                        mob.vy = ((76.0 - mob.y) * 0.08).clamp(-0.3, 0.3);
                    }
                    2 => {
                        // Perch over End Fountain (0, 66, 0) & emit Dragon Breath cloud!
                        mob.vx = ((0.5 - mob.x) * 0.1).clamp(-0.4, 0.4);
                        mob.vz = ((0.5 - mob.z) * 0.1).clamp(-0.4, 0.4);
                        mob.vy = ((66.0 - mob.y) * 0.1).clamp(-0.3, 0.3);
                        if mob.x * mob.x + mob.z * mob.z < 16.0 && *phase_ticks % 40 == 0 {
                            events.push(MobStepEvent::DragonBreath {
                                dim: mob.dimension,
                                x: px,
                                y: py,
                                z: pz,
                            });
                        }
                    }
                    _ => {}
                }
            }
            // D. Melee Combat (including Spider leap & Slime/Boss contact)
            if (goals
                & (goal_flags::MELEE_ATTACK
                    | goal_flags::SLIME_HOP_SPLIT
                    | goal_flags::BOSS_DRAGON
                    | goal_flags::IRON_GOLEM_DEFEND))
                != 0
                && d2 <= 4.5
                && mob.attack_cooldown == 0
            {
                let dmg = mob.melee_damage(difficulty);
                if dmg > 0.0 {
                    mob.attack_cooldown = 20;
                    let kb = crate::combat::knockback_vector(mob.x, mob.z, px, pz, false);
                    events.push(MobStepEvent::MeleePlayer {
                        mob_eid: mob.entity_id,
                        player_eid: pid,
                        damage: dmg,
                        kb,
                    });
                }
            }

            // Approach / Hover / Strafe movement
            let keep_dist2 = if (flags & entity_flags::RANGED) != 0 { 64.0 } else { 2.25 };
            let spd = mob.step_speed();
            if d2 > keep_dist2 {
                mob.vx = (dx / dist) * spd;
                mob.vz = (dz / dist) * spd;
            } else {
                mob.vx = 0.0;
                mob.vz = 0.0;
            }
            if (flags & entity_flags::FLYING) != 0 {
                let desired_y = py + 3.0;
                mob.vy = ((desired_y - mob.y) * 0.12).clamp(-0.25, 0.25);
            }
            return true;
        } else {
            if let MobExtra::Creeper { fuse } = &mut mob.extra {
                *fuse = 0;
            }
            mob.goal = AiGoal::Wander;
        }
    }

    // 4b. Tamed companion (Wolf / Cat / Horse) follows its owner when > 3.5 blocks away!
    if let MobExtra::Tamed { owner_eid } = mob.extra {
        if let Some(owner) = players
            .iter()
            .find(|pt| pt.entity_id == owner_eid && pt.dimension == mob.dimension)
        {
            let dx = owner.x - mob.x;
            let dz = owner.z - mob.z;
            let d2 = dx * dx + dz * dz;
            mob.yaw = (-dx).atan2(dz).to_degrees() as f32;
            if d2 > 12.25 {
                let dist = d2.sqrt().max(1e-4);
                let spd = mob.step_speed() * 1.25;
                mob.vx = (dx / dist) * spd;
                mob.vz = (dz / dist) * spd;
            } else {
                mob.vx = 0.0;
                mob.vz = 0.0;
            }
            return true;
        }
    }

    // 5. Passive Tempt Goal (follow survival player holding food in `def.breed_tag`!)
    if (goals & goal_flags::TEMPT_FOOD) != 0 && !matches!(mob.goal, AiGoal::PanicFlee { .. }) {
        let mut tempted: Option<(i32, f64, f64, f64)> = None;
        for pt in players {
            if pt.dimension != mob.dimension || !mob.is_tempted_by(pt.held_item_id) {
                continue;
            }
            let d2 = (pt.x - mob.x).powi(2) + (pt.z - mob.z).powi(2);
            if d2 <= 100.0 && tempted.map(|t| d2 < t.3).unwrap_or(true) {
                tempted = Some((pt.entity_id, pt.x, pt.z, d2));
            }
        }
        if let Some((pid, px, pz, d2)) = tempted {
            mob.goal = AiGoal::TemptFollow { target_eid: pid };
            let dx = px - mob.x;
            let dz = pz - mob.z;
            let dist = (dx * dx + dz * dz).sqrt().max(1e-4);
            mob.yaw = (-dx).atan2(dz).to_degrees() as f32;
            if d2 > 4.0 {
                let spd = mob.step_speed() * 1.1;
                mob.vx = (dx / dist) * spd;
                mob.vz = (dz / dist) * spd;
            } else {
                mob.vx = 0.0;
                mob.vz = 0.0;
            }
            return true;
        } else if matches!(mob.goal, AiGoal::TemptFollow { .. }) {
            mob.goal = AiGoal::Wander;
        }
    }

    // 6. Panic Flee / Random Stroll / Flying 3D Wander / Aquatic Swim
    match mob.goal {
        AiGoal::PanicFlee { ticks_left } => {
            let cur_spd = (mob.vx * mob.vx + mob.vz * mob.vz).sqrt();
            let flee_spd = mob.step_speed() * 1.4;
            if cur_spd > flee_spd {
                let scale = flee_spd / cur_spd;
                mob.vx *= scale;
                mob.vz *= scale;
            }
            if ticks_left <= 2 {
                mob.goal = AiGoal::Wander;
            } else {
                mob.goal = AiGoal::PanicFlee {
                    ticks_left: ticks_left - 2,
                };
            }
        }
        AiGoal::Idle | AiGoal::Wander | AiGoal::ChasePlayer { .. } | AiGoal::ChaseMob { .. } | AiGoal::TemptFollow { .. } => {
            if mob.move_timer == 0 {
                let h = (global_tick.wrapping_mul(6364136223846793005) ^ (mob.entity_id as u64))
                    .wrapping_add(seed);
                let angle = ((h & 0xFF) as f64 / 256.0) * std::f64::consts::TAU;
                let spd = mob.step_speed();
                mob.vx = angle.cos() * spd;
                mob.vz = angle.sin() * spd;
                if (flags & entity_flags::FLYING) != 0 || (goals & goal_flags::FLY_WANDER) != 0 {
                    mob.vy = ((((h >> 16) % 5) as i64 - 2) as f64) * 0.08;
                } else {
                    mob.vy = 0.0;
                }
                mob.yaw = angle.to_degrees() as f32;
                mob.move_timer = 15 + ((h >> 8) % 25) as u16;
            } else {
                mob.move_timer = mob.move_timer.saturating_sub(1);
            }
        }
    }

    true
}

pub struct DroppedItemEntity {
    pub entity_id: i32,
    pub uuid: Uuid,
    pub dimension: Dimension,
    pub item: ItemStack,
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub pickup_delay: u16,
    pub age_ticks: u16,
    /// Vanilla `deltaMovement`.
    pub vx: f64,
    pub vy: f64,
    pub vz: f64,
    pub on_ground: bool,
    /// Entity `tickCount`.
    pub tick_count: u32,
    /// `wasTouchingWater` + `fluidHeight[water]`, `fluidHeight[lava]`.
    pub in_water: bool,
    pub water_h: f64,
    pub lava_h: f64,
}

/// Any entity type AtomicMC has no dedicated simulation for yet (displays, markers,
/// interaction entities, decorations, ...). Tracked, selectable, killable and persisted with
/// its summon NBT so it behaves like an inert vanilla entity.
pub struct GenericEntity {
    pub entity_id: i32,
    pub uuid: Uuid,
    pub entity_type_id: u16,
    pub dimension: Dimension,
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub yaw: f32,
    pub pitch: f32,
    pub nbt: Option<Box<crate::vanilla::nbt::Compound>>,
}

/// `ExperienceOrb`: `value` points per orb, `count` merged orbs of that value.
pub struct ExperienceOrbEntity {
    pub entity_id: i32,
    pub uuid: Uuid,
    pub dimension: Dimension,
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub vx: f64,
    pub vy: f64,
    pub vz: f64,
    pub value: i32,
    pub count: i32,
    pub age: i16,
    pub health: i16,
    pub tick_count: u32,
    pub on_ground: bool,
    /// `followingPlayer` entity id.
    pub following: Option<i32>,
}

/// `FallingBlockEntity` (sand, gravel, concrete powder, anvils, ...).
pub struct FallingBlockEntity {
    pub entity_id: i32,
    pub uuid: Uuid,
    pub dimension: Dimension,
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub vx: f64,
    pub vy: f64,
    pub vz: f64,
    pub state: u16,
    pub time: u32,
    pub on_ground: bool,
    pub drop_item: bool,
}

pub struct PrimedTntEntity {
    pub entity_id: i32,
    pub uuid: Uuid,
    pub dimension: Dimension,
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub fuse_ticks: u16,
    pub vx: f64,
    pub vy: f64,
    pub vz: f64,
    pub on_ground: bool,
}

#[derive(Debug, Clone, Copy)]
pub enum ProjectileKind {
    Arrow { punch: u8, flame: bool, pierce_left: u8 },
    Trident { loyalty: u8, channeling: bool, item: ItemStack },
    EnderPearl,
    WindCharge,
    WitherSkull { blue: bool },
    Snowball,
    Egg,
    ExperienceBottle,
    /// Splash or lingering potion; contents in `ArrowProjectile::item`.
    Potion { lingering: bool },
    /// Ghast fireball with its explosion power.
    Fireball { power: u8 },
    SmallFireball,
}

impl ProjectileKind {
    /// Registry name of the entity type this projectile kind spawns as.
    pub fn type_name(&self) -> &'static str {
        match self {
            ProjectileKind::Arrow { .. } => "arrow",
            ProjectileKind::Trident { .. } => "trident",
            ProjectileKind::EnderPearl => "ender_pearl",
            ProjectileKind::WindCharge => "wind_charge",
            ProjectileKind::WitherSkull { .. } => "wither_skull",
            ProjectileKind::Snowball => "snowball",
            ProjectileKind::Egg => "egg",
            ProjectileKind::ExperienceBottle => "experience_bottle",
            ProjectileKind::Potion { lingering: false } => "splash_potion",
            ProjectileKind::Potion { lingering: true } => "lingering_potion",
            ProjectileKind::Fireball { .. } => "fireball",
            ProjectileKind::SmallFireball => "small_fireball",
        }
    }

    /// `AbstractArrow` subclasses (move-then-drag, stick in blocks).
    pub fn is_arrow_like(&self) -> bool {
        matches!(self, ProjectileKind::Arrow { .. } | ProjectileKind::Trident { .. })
    }

    /// `ThrowableProjectile` subclasses (gravity + drag before the move).
    pub fn is_throwable(&self) -> bool {
        matches!(
            self,
            ProjectileKind::EnderPearl | ProjectileKind::Snowball | ProjectileKind::Egg | ProjectileKind::ExperienceBottle | ProjectileKind::Potion { .. }
        )
    }

    /// Kind + base damage for a summoned entity type name.
    pub fn for_summon(name: &str) -> Option<(ProjectileKind, f32)> {
        Some(match name {
            "arrow" => (ProjectileKind::Arrow { punch: 0, flame: false, pierce_left: 0 }, 2.0),
            "trident" => (
                ProjectileKind::Trident {
                    loyalty: 0,
                    channeling: false,
                    item: ItemStack::new(atomic_data::item_id_by_name("trident").map_or(0, |i| i as i32), 1),
                },
                8.0,
            ),
            "ender_pearl" => (ProjectileKind::EnderPearl, 0.0),
            "snowball" => (ProjectileKind::Snowball, 0.0),
            "egg" => (ProjectileKind::Egg, 0.0),
            "experience_bottle" => (ProjectileKind::ExperienceBottle, 0.0),
            "splash_potion" => (ProjectileKind::Potion { lingering: false }, 0.0),
            "lingering_potion" => (ProjectileKind::Potion { lingering: true }, 0.0),
            "wind_charge" => (ProjectileKind::WindCharge, 0.0),
            "wither_skull" => (ProjectileKind::WitherSkull { blue: false }, 8.0),
            "fireball" => (ProjectileKind::Fireball { power: 1 }, 6.0),
            "small_fireball" => (ProjectileKind::SmallFireball, 5.0),
            _ => return None,
        })
    }
}

pub struct ArrowProjectile {
    pub entity_id: i32,
    pub uuid: Uuid,
    pub shooter_id: i32,
    pub dimension: Dimension,
    pub kind: ProjectileKind,
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub vx: f64,
    pub vy: f64,
    pub vz: f64,
    pub damage: f32,
    pub age_ticks: u16,
    /// `AbstractArrow.inGround`
    pub in_ground: bool,
    /// `AbstractArrow.life` (despawn counter while stuck)
    pub life: u16,
    /// Block state the arrow is stuck in (`lastState`).
    pub last_state: u16,
    /// `isCritArrow`
    pub crit: bool,
    /// On fire (Flame bows): ignites what it hits.
    pub fire: bool,
    /// `ThrownTrident.dealtDamage`
    pub dealt: bool,
    /// Returning loyalty trident.
    pub no_physics: bool,
    /// `Projectile.leftOwner`: the owner can be hit again.
    pub left_owner: bool,
    pub shake: u8,
    /// `AbstractArrow.Pickup`: 0 disallowed, 1 allowed, 2 creative only.
    pub pickup: u8,
    /// Weapon that fired it (enchantments).
    pub weapon: ItemStack,
    /// Pickup item / potion contents.
    pub item: ItemStack,
    /// Entities already pierced.
    pub hit_ids: Vec<i32>,
}

impl ArrowProjectile {
    pub fn new(dimension: Dimension, kind: ProjectileKind, pos: [f64; 3], vel: [f64; 3], damage: f32) -> Self {
        ArrowProjectile {
            entity_id: 0,
            uuid: Uuid::nil(),
            shooter_id: -1,
            dimension,
            kind,
            x: pos[0],
            y: pos[1],
            z: pos[2],
            vx: vel[0],
            vy: vel[1],
            vz: vel[2],
            damage,
            age_ticks: 0,
            in_ground: false,
            life: 0,
            last_state: 0,
            crit: false,
            fire: false,
            dealt: false,
            no_physics: false,
            left_owner: false,
            shake: 0,
            pickup: 0,
            weapon: ItemStack::EMPTY,
            item: ItemStack::EMPTY,
            hit_ids: Vec::new(),
        }
    }
}

/// Persistent AoE status-effect cloud (Lingering Potions & Ender Dragon Breath!).
pub struct AreaEffectCloud {
    pub entity_id: i32,
    pub uuid: Uuid,
    pub dimension: Dimension,
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub radius: f64,
    pub effect_id: u8,
    pub amplifier: u8,
    pub effect_duration: i32,
    pub ticks_left: u16,
}

/// Active multi-wave Pillager Raid state (triggered by Bad Omen near a Villager!).
pub struct ActiveRaid {
    pub uuid: Uuid,
    pub dimension: Dimension,
    pub center: BlockPos,
    pub wave: u8,
    pub max_waves: u8,
    pub raider_eids: Vec<i32>,
}

/// Find solid standing Y near `(x, cur_y, z)` so mobs step cleanly over 1-block ledges and caves.
pub fn resolve_mob_ground_y(world: &TenantWorld, x: f64, cur_y: f64, z: f64) -> Option<f64> {
    let bx = x.floor() as i32;
    let bz = z.floor() as i32;
    let by = cur_y.floor() as i32;
    for dy in [0, 1, -1, -2] {
        let foot = by + dy;
        let below = world.get_block(BlockPos::new(bx, foot - 1, bz));
        let at = world.get_block(BlockPos::new(bx, foot, bz));
        let head = world.get_block(BlockPos::new(bx, foot + 1, bz));
        if blocks::is_solid_collision(below)
            && !blocks::is_solid_collision(at)
            && !blocks::is_solid_collision(head)
        {
            return Some(foot as f64);
        }
    }
    None
}

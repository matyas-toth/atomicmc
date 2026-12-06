//! Goal-Driven Mob AI, Hostile Spawning, Creeper Fuses, Primed TNT & Dropped Item Entities.

use atomic_protocol::items::{self, ItemStack};
use atomic_protocol::{
    CHICKEN_ENTITY_TYPE_ID, COW_ENTITY_TYPE_ID, CREEPER_ENTITY_TYPE_ID, PIG_ENTITY_TYPE_ID,
    SHEEP_ENTITY_TYPE_ID, SKELETON_ENTITY_TYPE_ID, SPIDER_ENTITY_TYPE_ID, ZOMBIE_ENTITY_TYPE_ID,
};
use atomic_protocol::types::BlockPos;
use atomic_world::blocks;
use atomic_world::overlay::TenantWorld;
use atomic_world::Dimension;
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MobKind {
    Pig,
    Cow,
    Sheep,
    Chicken,
    Zombie,
    Skeleton,
    Creeper,
    Spider,
}

impl MobKind {
    pub const fn entity_type_id(self) -> i32 {
        match self {
            Self::Pig => PIG_ENTITY_TYPE_ID,
            Self::Cow => COW_ENTITY_TYPE_ID,
            Self::Sheep => SHEEP_ENTITY_TYPE_ID,
            Self::Chicken => CHICKEN_ENTITY_TYPE_ID,
            Self::Zombie => ZOMBIE_ENTITY_TYPE_ID,
            Self::Skeleton => SKELETON_ENTITY_TYPE_ID,
            Self::Creeper => CREEPER_ENTITY_TYPE_ID,
            Self::Spider => SPIDER_ENTITY_TYPE_ID,
        }
    }

    pub const fn is_hostile(self) -> bool {
        matches!(self, Self::Zombie | Self::Skeleton | Self::Creeper | Self::Spider)
    }

    pub const fn burns_in_daylight(self) -> bool {
        matches!(self, Self::Zombie | Self::Skeleton)
    }

    pub const fn max_health(self) -> f32 {
        match self {
            Self::Chicken => 4.0,
            Self::Sheep => 8.0,
            Self::Pig | Self::Cow => 10.0,
            Self::Spider => 16.0,
            Self::Zombie | Self::Skeleton | Self::Creeper => 20.0,
        }
    }

    pub const fn melee_damage(self, difficulty: u8) -> f32 {
        let base = match self {
            Self::Zombie | Self::Skeleton => 3.0,
            Self::Spider => 2.0,
            _ => 0.0,
        };
        match difficulty {
            0 => 0.0,
            1 => base * 0.75,
            2 => base,
            _ => base * 1.5,
        }
    }

    pub const fn move_speed(self) -> f64 {
        match self {
            Self::Spider => 0.24,
            Self::Zombie | Self::Skeleton | Self::Creeper => 0.18,
            Self::Pig | Self::Cow | Self::Sheep | Self::Chicken => 0.13,
        }
    }

    pub fn death_drops(self) -> (Vec<ItemStack>, i32) {
        match self {
            Self::Pig => (vec![ItemStack::new(items::PORKCHOP, 2)], 2),
            Self::Cow => (
                vec![ItemStack::new(items::BEEF, 2), ItemStack::new(items::LEATHER, 1)],
                2,
            ),
            Self::Sheep => (
                vec![ItemStack::new(items::MUTTON, 2), ItemStack::new(items::WHITE_WOOL, 1)],
                2,
            ),
            Self::Chicken => (
                vec![ItemStack::new(items::CHICKEN, 1), ItemStack::new(items::FEATHER, 1)],
                1,
            ),
            Self::Zombie => (vec![ItemStack::new(items::ROTTEN_FLESH, 1)], 5),
            Self::Skeleton => (
                vec![ItemStack::new(items::BONE, 2), ItemStack::new(items::ARROW, 2)],
                5,
            ),
            Self::Creeper => (vec![ItemStack::new(items::GUNPOWDER, 2)], 5),
            Self::Spider => (vec![ItemStack::new(items::STRING, 2)], 5),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AiGoal {
    Idle,
    Wander,
    PanicFlee { ticks_left: u16 },
    ChasePlayer { target_eid: i32 },
}

pub struct WorldMob {
    pub entity_id: i32,
    pub uuid: Uuid,
    pub kind: MobKind,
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
    pub creeper_fuse: u8,
    pub move_timer: u16,
    pub goal: AiGoal,
}

impl WorldMob {
    pub fn new(entity_id: i32, uuid: Uuid, kind: MobKind, dim: Dimension, x: f64, y: f64, z: f64) -> Self {
        Self {
            entity_id,
            uuid,
            kind,
            dimension: dim,
            x,
            y,
            z,
            yaw: 0.0,
            vx: 0.0,
            vy: 0.0,
            vz: 0.0,
            health: kind.max_health(),
            invulnerable_ticks: 0,
            attack_cooldown: 0,
            creeper_fuse: 0,
            move_timer: 20,
            goal: AiGoal::Idle,
        }
    }

    pub fn entity_type(&self) -> i32 {
        self.kind.entity_type_id()
    }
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
}

pub struct PrimedTntEntity {
    pub entity_id: i32,
    pub uuid: Uuid,
    pub dimension: Dimension,
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub fuse_ticks: u16,
}

pub struct ArrowProjectile {
    pub entity_id: i32,
    pub uuid: Uuid,
    pub shooter_id: i32,
    pub dimension: Dimension,
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub vx: f64,
    pub vy: f64,
    pub vz: f64,
    pub damage: f32,
    pub age_ticks: u16,
}

/// Find solid standing Y near `(x, cur_y, z)` so mobs step cleanly over 1-block ledges and caves.
pub fn resolve_mob_ground_y(world: &TenantWorld, x: f64, cur_y: f64, z: f64) -> Option<f64> {
    let bx = x.floor() as i32;
    let bz = z.floor() as i32;
    let by = cur_y.floor() as i32;
    // Check same level, +1 step-up, -1/-2 step-down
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

//! Data-Driven Compositional Mob AI Engine covering ALL 151 Minecraft 1.21.8 entity types.
//!
//! Zero hardcoded `MobKind` enum or per-mob match bloat: every mob reads its immutable attributes,
//! `entity_flags`, compositional `goal_flags`, `SpecialHook`, `breed_tag`, and compiled loot table
//! directly from `atomic_data::ENTITY_TYPES` in `.rodata` (0 bytes/tenant RAM).

use atomic_data::{entity_flags, EntityTypeDef, SpecialHook};
use atomic_protocol::items::ItemStack;
use atomic_protocol::types::BlockPos;
use atomic_world::Dimension;
use uuid::Uuid;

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

/// What mobs keep that most of them never need.
#[derive(Debug, Clone, Default)]
pub struct Keep {
    /// Bogged without mushrooms, snow golem without its pumpkin.
    pub sheared: bool,
    /// Donkeys and llamas with a chest, and what is in it.
    pub chest: bool,
    pub items: Vec<ItemStack>,
    /// Growth players fed, given back when a baby is grown (`AgeableMob.forcedAge`).
    pub forced_age: i32,
    /// Ocelots that trust players.
    pub trusting: bool,
    /// `AbstractHorse.temper`
    pub temper: i32,
    /// `Llama.strength` - 1
    pub strength: u8,
    /// Effects of the next stew from a brown mooshroom.
    pub stew: Vec<(u8, i32)>,
    /// `ZombieVillager.villagerConversionTime` and who started it.
    pub converting: i32,
    pub converter: Option<Uuid>,
    /// `getPersistentAngerTarget`
    pub angry_at: Option<Uuid>,
    /// `Dolphin.gotFish`
    pub got_fish: bool,
    /// Who made it fall in love.
    pub love_cause: Option<Uuid>,
    /// Ticks since a horse opened its mouth, and how long it still stands on its hind legs.
    pub mouth: u8,
    pub rears: u8,
    /// Bolt a mooshroom changed at.
    pub struck: i32,
    /// Creeper that was lit.
    pub ignited: bool,
    /// Ticks an endermite has lived, a trader or its llama has left.
    pub life: i32,
    /// Everything else its NBT said (see `vanilla::entity_state`).
    pub nbt: Option<Box<crate::vanilla::nbt::Compound>>,
    /// Trades, profession and reputation.
    pub villager: Option<Box<crate::vanilla::villager::Villager>>,
    /// Memories of mobs that have a brain, and what comes of them.
    pub brain: Option<Box<crate::mob::brain::Brain>>,
    /// Anger and hearing of a warden.
    pub warden: Option<Box<crate::mob::warden::State>>,
    pub dragon: Option<Box<crate::mob::dragon::Dragon>>,
    /// `getSleepingPos`
    pub sleeping: Option<BlockPos>,
    /// What makes an armor stand.
    pub stand: Option<Box<crate::vanilla::armor_stand::Stand>>,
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
    /// Where it looks up or down before its mind takes over
    pub laid: f32,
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
    /// State only some kinds have.
    pub keep: Option<Box<Keep>>,
    pub is_baby: bool,
    pub extra: MobExtra,
    pub ext: Option<Box<MobExt>>,
    /// AI and physics; only mobs that have been near a player have it.
    pub ai: Option<Box<crate::mob::MobAi>>,
    /// Growing up below 0, breeding cooldown above.
    pub age: i32,
    /// Outside the activation range the mob still ticks until this game time.
    pub active_until: u64,
    /// `noActionTime`
    pub no_action: i32,
    /// `lastHurtByMob` and when.
    pub last_hurt_by: Option<(i32, u64)>,
    /// `lastHurtByPlayer` and when.
    pub hurt_by_player: Option<(i32, u64)>,
    /// Last damage type and when.
    pub last_damage: Option<(i32, u64)>,
    /// Main hand, off hand, feet, legs, chest, head, body, saddle.
    pub equipment: Option<Box<[ItemStack; 8]>>,
    /// First passenger and what this one sits on (see `vanilla::riding`).
    pub rider: Option<i32>,
    pub vehicle: Option<i32>,
    pub sitting: bool,
    /// Block an enderman carries.
    pub carried: u16,
    /// Creeper hit by lightning.
    pub charged: bool,
    /// Ticks until a chicken lays its next egg.
    pub egg_time: i32,
    pub player_created: bool,
    /// Sheep wool colour, collar of wolves and cats.
    pub color: u8,
    /// Index into [`variants`] of the kind, or the number vanilla uses.
    pub variant: i32,
    /// Owner of a tamed animal, also while offline.
    pub owner_uuid: Option<Uuid>,
    /// `restrictTo(pos, radius)`
    pub home: Option<(BlockPos, i32)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VehicleKind {
    Boat,
    Minecart,
    ChestMinecart,
    HopperMinecart,
    FurnaceMinecart,
    TntMinecart,
    SpawnerMinecart,
    CommandMinecart,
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
    /// Hopper minecarts stop collecting on a powered activator rail.
    pub enabled: bool,
    pub phys: crate::vanilla::vehicle::VehiclePhys,
}

/// Variants of a kind of animal in the order clients know them.
pub fn variants(kind: &str) -> &'static [&'static str] {
    match kind {
        "cow" | "pig" | "chicken" | "frog" => &["cold", "temperate", "warm"],
        "mooshroom" => &["red", "brown"],
        "wolf" => &["ashen", "black", "chestnut", "pale", "rusty", "snowy", "spotted", "striped", "woods"],
        "cat" => &["all_black", "black", "british_shorthair", "calico", "jellie", "persian", "ragdoll", "red", "siamese", "tabby", "white"],
        "fox" => &["red", "snow"],
        "salmon" => &["small", "medium", "large"],
        "axolotl" => &["lucy", "wild", "gold", "cyan", "blue"],
        "parrot" => &["red_blue", "blue", "green", "yellow_blue", "gray"],
        "rabbit" => &["brown", "white", "black", "white_splotched", "gold", "salt"],
        "llama" | "trader_llama" => &["creamy", "white", "brown", "gray"],
        _ => &[],
    }
}

pub fn default_variant(kind: &str) -> i32 {
    match kind {
        "cow" | "pig" | "chicken" | "frog" | "cat" | "salmon" => 1,
        "wolf" => 3,
        _ => 0,
    }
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
            _ => MobExtra::None,
        };
        let keep = def.and_then(|d| match d.name {
            "trader_llama" => Some(Box::new(Keep { life: 47999, ..Default::default() })),
            "armor_stand" => Some(Box::new(Keep { stand: Some(Default::default()), ..Default::default() })),
            n if crate::vanilla::villager::has_trade_data(n) => Some(Box::new(Keep {
                villager: Some(Default::default()),
                brain: (n == "villager").then(Default::default),
                ..Default::default()
            })),
            n if crate::mob::minds::has_mind(n) => Some(Box::new(Keep {
                brain: Some(Default::default()),
                warden: (n == "warden").then(Default::default),
                ..Default::default()
            })),
            _ => None,
        });
        Self {
            entity_id,
            uuid,
            entity_type_id,
            dimension: dim,
            x,
            y,
            z,
            yaw: 0.0,
            laid: 0.0,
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
            keep,
            is_baby: false,
            extra,
            ext: None,
            ai: None,
            age: 0,
            active_until: 0,
            no_action: 0,
            last_hurt_by: None,
            hurt_by_player: None,
            last_damage: None,
            equipment: None,
            rider: None,
            vehicle: None,
            // Bats hang about until something moves.
            sitting: def.is_some_and(|d| d.name == "bat"),
            carried: 0,
            charged: false,
            egg_time: 6000,
            player_created: false,
            color: def.map_or(0, |d| match d.name {
                "wolf" | "cat" => 14,
                "shulker" => 16,
                _ => 0,
            }),
            variant: def.map_or(0, |d| default_variant(d.name)),
            owner_uuid: None,
            home: None,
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

    pub fn home(&self) -> Option<(BlockPos, i32)> {
        self.home
    }

    pub fn pitch(&self) -> f32 {
        self.ai.as_ref().map_or(self.laid, |a| a.pitch)
    }

    pub fn owner(&self) -> Option<i32> {
        match self.extra {
            MobExtra::Tamed { owner_eid } => Some(owner_eid),
            _ => None,
        }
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

    /// `Slime.setSize`: health, speed and damage come with the size.
    pub fn set_slime_size(&mut self, size: u8) {
        use crate::vanilla::attributes::{attr, get_mut};
        self.extra = MobExtra::Slime { size };
        let n = size as f64;
        let magma = self.def().name == "magma_cube";
        let l = &mut self.ext_mut().attributes;
        get_mut(l, attr::MAX_HEALTH).base = Some(n * n);
        get_mut(l, attr::MOVEMENT_SPEED).base = Some((0.2f32 + 0.1f32 * size as f32) as f64);
        get_mut(l, attr::ATTACK_DAMAGE).base = Some(n);
        if magma {
            get_mut(l, attr::ARMOR).base = Some(n * 3.0);
        }
        self.health = (n * n) as f32;
    }

    /// `SPEED_MODIFIER_BABY` of zombies and piglins.
    pub fn baby_speed(&mut self) {
        use crate::vanilla::attributes::{attr, get_mut, Modifier, Op};
        let k = match self.def().name {
            "zombie" | "husk" | "drowned" | "zombie_villager" | "zombified_piglin" => 0.5,
            "piglin" => 0.2f32 as f64,
            _ => return,
        };
        if !self.is_baby && self.ext.is_none() {
            return;
        }
        let baby = self.is_baby;
        let a = get_mut(&mut self.ext_mut().attributes, attr::MOVEMENT_SPEED);
        a.modifiers.retain(|m| m.id != "minecraft:baby");
        if baby {
            a.modifiers.push(Modifier { id: "minecraft:baby".into(), amount: k, op: Op::AddMultipliedBase });
        }
    }

    /// What values read from NBT do to attributes.
    pub fn after_load(&mut self) {
        use crate::vanilla::attributes::{attr, get_mut};
        let size = self.keep.as_ref().and_then(|k| k.nbt.as_ref()).and_then(|n| n.get("size")).and_then(|v| v.as_f64());
        let set = match self.def().name {
            "phantom" => size.map(|s| (attr::ATTACK_DAMAGE, 6.0 + s)),
            "hoglin" if self.is_baby => Some((attr::ATTACK_DAMAGE, 0.5)),
            "rabbit" if self.variant == 99 => Some((attr::ARMOR, 8.0)),
            _ => None,
        };
        if let Some((a, v)) = set {
            get_mut(&mut self.ext_mut().attributes, a).base = Some(v);
        }
        self.baby_speed();
    }

    /// `setGuaranteedDrop`
    pub fn always_drop(&mut self, slot: usize) {
        use crate::vanilla::nbt::Tag;
        let n = self.keep_mut().nbt.get_or_insert_with(Default::default);
        let mut c = match n.remove("drop_chances") {
            Some(Tag::Compound(c)) => c,
            _ => Default::default(),
        };
        c.put(crate::vanilla::equipment::SLOT_NAMES[slot], Tag::Float(2.0));
        n.put("drop_chances", Tag::Compound(c));
    }

    /// `DropChances.byEquipment`
    pub fn set_drop_chance(&mut self, slot: usize, chance: f32) {
        use crate::vanilla::nbt::{Compound, Tag};
        let n = self.keep_mut().nbt.get_or_insert_with(Default::default);
        if n.get("drop_chances").is_none() {
            n.put("drop_chances", Tag::Compound(Compound::new()));
        }
        if let Some(Tag::Compound(c)) = n.get_mut("drop_chances") {
            c.put(crate::vanilla::equipment::SLOT_NAMES[slot], Tag::Float(chance));
        }
    }

    pub fn drop_chance(&self, slot: usize) -> f32 {
        let c = self.keep.as_ref().and_then(|k| k.nbt.as_ref()).and_then(|n| n.get("drop_chances"));
        let c = c.and_then(|c| c.as_compound()).and_then(|c| c.get(crate::vanilla::equipment::SLOT_NAMES[slot]));
        c.and_then(|v| v.as_f64()).map_or(0.085, |v| v as f32)
    }

    /// `canPickUpLoot`: what NBT says, piglins do unless it says otherwise.
    pub fn picks_up(&self) -> bool {
        let n = self.keep.as_ref().and_then(|k| k.nbt.as_ref()).and_then(|n| n.get("CanPickUpLoot")).and_then(|v| v.as_f64());
        n.map_or(matches!(self.def().name, "piglin" | "piglin_brute"), |v| v != 0.0)
    }

    pub fn let_pick_up(&mut self) {
        self.keep_mut().nbt.get_or_insert_with(Default::default).put("CanPickUpLoot", crate::vanilla::nbt::Tag::Byte(1));
    }

    pub fn equipment_mut(&mut self) -> &mut [ItemStack; 8] {
        self.equipment.get_or_insert_with(|| Box::new([ItemStack::EMPTY; 8]))
    }

    pub fn keep_mut(&mut self) -> &mut Keep {
        self.keep.get_or_insert_with(Default::default)
    }

    /// `Llama.getStrength`
    pub fn strength(&self) -> u8 {
        self.keep.as_ref().map_or(0, |k| k.strength) + 1
    }

    pub fn worn(&self, slot: usize) -> ItemStack {
        self.equipment.as_ref().map_or(ItemStack::EMPTY, |e| e[slot])
    }

    pub fn wear(&mut self, slot: usize, s: ItemStack) {
        self.equipment.get_or_insert_with(|| Box::new([ItemStack::EMPTY; 8]))[slot] = s;
    }

    pub fn saddled(&self) -> bool {
        !self.worn(7).is_empty()
    }

    pub fn tame(&self) -> bool {
        matches!(self.extra, MobExtra::Tamed { .. })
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
        crate::mob::living::max_health(self)
    }

    pub fn variant_name(&self) -> &'static str {
        variants(self.def().name).get(self.variant as usize).copied().unwrap_or("")
    }

    /// Whether a given held item tempts / feeds this mob (2-instruction `ITEM_TAGS` lookup!).
    #[inline]
    pub fn is_tempted_by(&self, item_id: i32) -> bool {
        let tag = self.def().breed_tag;
        tag != u16::MAX && item_id > 0 && atomic_data::item_has_tag(tag, item_id as u16)
    }
}

pub struct DroppedItemEntity {
    pub no_gravity: bool,
    pub fall_distance: f64,
    pub entity_id: i32,
    pub uuid: Uuid,
    pub dimension: Dimension,
    pub item: ItemStack,
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub pickup_delay: u16,
    pub age_ticks: i16,
    pub health: i16,
    /// `remainingFireTicks`
    pub fire: i16,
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
    /// How it moved this tick, for the blocks it touches.
    pub step: Option<ItemStep>,
}

#[derive(Debug, Clone, Copy)]
pub struct ItemStep {
    pub from: [f64; 3],
    /// Height of the fall that ended.
    pub fell: f64,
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
    /// Rockets fly and count; everything else rests.
    pub vel: [f64; 3],
    pub age: u32,
    /// What only some kinds count (see `vanilla::weather`).
    pub state: [i32; 5],
    pub collided: bool,
    pub nbt: Option<Box<crate::vanilla::nbt::Compound>>,
}

/// `ExperienceOrb`: `value` points per orb, `count` merged orbs of that value.
pub struct ExperienceOrbEntity {
    pub no_gravity: bool,
    pub fall_distance: f64,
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
    pub fire: i16,
    pub tick_count: u32,
    pub on_ground: bool,
    /// `followingPlayer` entity id.
    pub following: Option<i32>,
}

/// `FallingBlockEntity` (sand, gravel, concrete powder, anvils, ...).
pub struct FallingBlockEntity {
    pub no_gravity: bool,
    pub fall_distance: f64,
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
    pub no_gravity: bool,
    pub fall_distance: f64,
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
    BreezeWindCharge,
    DragonFireball,
    LlamaSpit,
    /// Whom it follows, which way it goes (-1 for none), for how many more steps, and how fast
    /// it wants to.
    ShulkerBullet { target: i32, dir: i8, steps: i16, d: [f64; 3] },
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
            ProjectileKind::BreezeWindCharge => "breeze_wind_charge",
            ProjectileKind::DragonFireball => "dragon_fireball",
            ProjectileKind::LlamaSpit => "llama_spit",
            ProjectileKind::ShulkerBullet { .. } => "shulker_bullet",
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

    /// `AbstractHurtingProjectile`: they fly by themselves.
    pub fn flies(&self) -> bool {
        use ProjectileKind::*;
        matches!(self, WindCharge | BreezeWindCharge | WitherSkull { .. } | Fireball { .. } | SmallFireball | DragonFireball)
    }

    /// `accelerationPower`
    pub fn power(&self) -> f64 {
        if self.flies() && !matches!(self, ProjectileKind::WindCharge | ProjectileKind::BreezeWindCharge) { 0.1 } else { 0.0 }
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
            "breeze_wind_charge" => (ProjectileKind::BreezeWindCharge, 0.0),
            "dragon_fireball" => (ProjectileKind::DragonFireball, 0.0),
            "llama_spit" => (ProjectileKind::LlamaSpit, 0.0),
            "shulker_bullet" => (ProjectileKind::ShulkerBullet { target: -1, dir: -1, steps: 0, d: [0.0; 3] }, 0.0),
            _ => return None,
        })
    }
}

pub struct ArrowProjectile {
    pub no_gravity: bool,
    pub entity_id: i32,
    pub uuid: Uuid,
    pub shooter_id: i32,
    /// `Projectile.owner`: who shot it, also while that one is away.
    pub owner: Option<Uuid>,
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
    /// `accelerationPower`
    pub power: f64,
    pub yaw: f32,
    pub pitch: f32,
    /// `lastDeflectedBy`
    pub turned_by: i32,
    /// What it went through and killed (`piercedAndKilledEntities`)
    pub killed: Vec<crate::vanilla::advancements::Subject>,
    /// `wasTouchingWater`, once it is known
    pub wet: Option<bool>,
}

impl ArrowProjectile {
    /// Entity type: the item decides between arrows.
    pub fn type_name(&self) -> &'static str {
        if self.kind.is_arrow_like() && self.kind.type_name() == "arrow" && !self.item.is_empty() {
            if atomic_protocol::items::item_name(self.item.item_id) == "spectral_arrow" {
                return "spectral_arrow";
            }
        }
        self.kind.type_name()
    }

    /// `ThrownTrident.tickDespawn`: one with Loyalty stays until its owner is back.
    pub fn waits_for_owner(&self) -> bool {
        matches!(self.kind, ProjectileKind::Trident { loyalty, .. } if loyalty > 0)
            && self.pickup == crate::vanilla::projectile::PICKUP_ALLOWED
    }

    pub fn new(dimension: Dimension, kind: ProjectileKind, pos: [f64; 3], vel: [f64; 3], damage: f32) -> Self {
        let (yaw, pitch) = Self::angles(vel);
        ArrowProjectile {
            no_gravity: false,
            entity_id: 0,
            uuid: Uuid::nil(),
            shooter_id: -1,
            owner: None,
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
            power: kind.power(),
            yaw,
            pitch,
            turned_by: -1,
            wet: None,
            killed: Vec::new(),
        }
    }

    /// Which way something with this motion points (`Projectile.shoot`)
    pub fn angles(v: [f64; 3]) -> (f32, f32) {
        let h = (v[0] * v[0] + v[2] * v[2]).sqrt();
        let deg = |a: f64| (a * 180.0 / std::f32::consts::PI as f64) as f32;
        (deg(crate::mob::atan2(v[0], v[2])), deg(crate::mob::atan2(v[1], h)))
    }

    /// `updateRotation` and `ProjectileUtil.rotateTowardsMovement`: turn towards the way `v` goes.
    pub fn turns(&mut self, v: [f64; 3]) {
        // lerpRotation
        let near = |from: f32, to: f32, k: f32| {
            let from = from + ((to - from) / 360.0 + 0.5).floor() * 360.0;
            from + k * (to - from)
        };
        let by = match self.kind {
            ProjectileKind::ShulkerBullet { .. } => 0.5,
            k if k.flies() => 0.2,
            _ => {
                let v = if self.no_physics { [-v[0], v[1], -v[2]] } else { v };
                let (yaw, pitch) = Self::angles(v);
                (self.yaw, self.pitch) = (near(self.yaw, yaw, 0.2), near(self.pitch, pitch, 0.2));
                return;
            }
        };
        if v == [0.0; 3] {
            return;
        }
        let h = (v[0] * v[0] + v[2] * v[2]).sqrt();
        let deg = |a: f64| (a * 180.0 / std::f32::consts::PI as f64) as f32;
        let (yaw, pitch) = (deg(crate::mob::atan2(v[2], v[0])) + 90.0, deg(crate::mob::atan2(h, v[1])) - 90.0);
        let whole = |mut from: f32, to: f32| {
            while to - from < -180.0 {
                from -= 360.0;
            }
            while to - from >= 180.0 {
                from += 360.0;
            }
            from + by * (to - from)
        };
        (self.yaw, self.pitch) = (whole(self.yaw, yaw), whole(self.pitch, pitch));
    }
}


//! `Entity.saveWithoutId` and `Entity.load` for every kind of entity.
//!
//! What the simulation works with lives in the entity structs. Everything else a kind of entity
//! knows is described by [`KINDS`], and only values that differ from their default are kept, as
//! NBT next to the entity: an ordinary cow costs nothing extra, and a saved world only says what is
//! special about its entities.

use super::attributes as at;
use super::cmd_data::item_from_nbt;
use super::entity_nbt::{block_state_from_nbt, block_state_nbt, item_nbt, items_with_slots, uuid_tag};
use super::nbt::{parse_snbt_compound, Compound, Tag};
use super::selector::{EntityKind, EntityView};
use crate::mob::special::Special;
use crate::mob_ai::*;
use crate::tenant::{TenantInner, TenantRuntime};
use atomic_protocol::items::ItemStack;
use atomic_protocol::text::Text;
use atomic_world::Dimension;
use rustc_hash::FxHashMap;
use std::sync::OnceLock;
use uuid::Uuid;

/// Every entity.
const ENTITY: &str = "Motion:[0d,0d,0d],Rotation:[0f,0f],fall_distance:0d,Fire:0s,Air:300s,OnGround:0b,Invulnerable:0b,PortalCooldown:0";
const ENTITY_OPT: &str = "CustomNameVisible:0b,Silent:0b,NoGravity:0b,Glowing:0b,TicksFrozen:0,HasVisualFire:0b,CustomName:{},data:{}";
const LIVING: &str = "HurtTime:0s,HurtByTimestamp:0,DeathTime:0s,AbsorptionAmount:0f,FallFlying:0b,Brain:{memories:{}},attributes:[]";
const MOB: &str = "CanPickUpLoot:0b,PersistenceRequired:0b,LeftHanded:0b";
const MOB_OPT: &str = "NoAI:0b,DeathLootTable:'minecraft:',DeathLootTableSeed:0L,drop_chances:{},home_pos:[I;0,0,0],home_radius:0,leash:{},SleepingX:0,\
SleepingY:0,SleepingZ:0,Team:''";
const AGEABLE: &str = "Age:0,ForcedAge:0,AgeLocked:0b";
const DISPLAY: &str = "transformation:{translation:[0f,0f,0f],left_rotation:[0f,0f,0f,1f],scale:[1f,1f,1f],right_rotation:[0f,0f,0f,1f]},\
interpolation_duration:0,teleport_duration:0,billboard:fixed,view_range:1f,shadow_radius:0f,shadow_strength:1f,width:0f,height:0f,glow_color_override:-1";

/// Names, what is always saved, what is only saved when set (with a value of its type).
const KINDS: &[(&str, &str, &str)] = &[
    (
        "armadillo axolotl bee camel cat chicken cow donkey fox frog goat happy_ghast hoglin horse llama mooshroom mule ocelot panda parrot pig \
         polar_bear rabbit sheep skeleton_horse sniffer strider trader_llama turtle wolf zombie_horse",
        "InLove:0",
        "LoveCause:[I;0,0,0,0]",
    ),
    ("camel donkey horse llama mule skeleton_horse trader_llama zombie_horse", "Bred:0b,EatingHaystack:0b,Tame:0b,Temper:0", "Owner:[I;0,0,0,0]"),
    ("donkey llama mule trader_llama", "ChestedHorse:0b", "Items:[]"),
    ("llama trader_llama", "Strength:1", ""),
    ("cow pig chicken frog", "variant:'minecraft:temperate'", ""),
    ("cat", "variant:'minecraft:black',CollarColor:14b", ""),
    ("wolf", "variant:'minecraft:pale',sound_variant:'minecraft:classic',CollarColor:14b", ""),
    ("cat parrot wolf", "Sitting:0b", "Owner:[I;0,0,0,0]"),
    ("bee enderman iron_golem polar_bear wolf zombified_piglin", "AngerTime:0", "AngryAt:[I;0,0,0,0]"),
    ("axolotl horse llama parrot trader_llama tropical_fish", "Variant:0", ""),
    ("axolotl cod pufferfish salmon tropical_fish", "FromBucket:0b", ""),
    ("tadpole", "FromBucket:1b,Age:0,AgeLocked:0b", ""),
    ("allay", "DuplicationCooldown:0L,Inventory:[],listener:{selector:{tick:-1L},event_delay:0}", ""),
    ("armadillo", "scute_time:6000,state:idle", ""),
    ("bat", "BatFlags:0b", ""),
    ("bee", "CannotEnterHiveTicks:0,CropsGrownSincePollination:0,HasNectar:0b,HasStung:0b,TicksSincePollination:0", "hive_pos:[I;0,0,0],flower_pos:[I;0,0,0]"),
    ("bogged", "sheared:0b", ""),
    ("camel", "LastPoseTick:0L", ""),
    ("chicken", "EggLayTime:6000,IsChickenJockey:0b", ""),
    ("creaking", "", "home_pos:[I;0,0,0]"),
    ("creeper", "ExplosionRadius:3b,Fuse:30s,ignited:0b,powered:0b", ""),
    ("dolphin", "GotFish:0b,Moistness:2400", ""),
    ("drowned husk zombie zombie_villager zombified_piglin", "CanBreakDoors:0b,DrownedConversionTime:-1,InWaterTime:-1", ""),
    ("drowned husk piglin zoglin zombie zombie_villager zombified_piglin", "IsBaby:0b", ""),
    ("ender_dragon", "DragonDeathTime:0,DragonPhase:10", ""),
    ("enderman", "", "carriedBlockState:{}"),
    ("endermite", "Lifetime:0", ""),
    ("evoker illusioner", "SpellTicks:0", ""),
    ("evoker illusioner pillager ravager vindicator witch", "CanJoinRaid:0b,PatrolLeader:0b,Patrolling:0b,Wave:0", "patrol_target:[I;0,0,0],RaidId:0"),
    ("fox", "Crouching:0b,Sitting:0b,Sleeping:0b,Trusted:[],Type:red", ""),
    ("ghast", "ExplosionPower:1b", ""),
    ("glow_squid", "DarkTicksRemaining:0", ""),
    ("goat", "HasLeftHorn:1b,HasRightHorn:1b,IsScreamingGoat:0b", ""),
    ("happy_ghast", "still_timeout:0", ""),
    ("hoglin", "CannotBeHunted:0b", ""),
    ("hoglin piglin piglin_brute", "IsImmuneToZombification:0b,TimeInOverworld:0", ""),
    ("iron_golem", "PlayerCreated:0b", ""),
    ("magma_cube slime", "Size:0,wasOnGround:0b", ""),
    ("mooshroom", "Type:red", "stew_effects:[]"),
    ("ocelot", "Trusting:0b", ""),
    ("panda", "MainGene:normal,HiddenGene:normal", ""),
    ("phantom", "size:0", "anchor_pos:[I;0,0,0]"),
    ("piglin", "CannotHunt:0b,Inventory:[]", ""),
    ("piglin piglin_brute pillager", "CanPickUpLoot:1b", ""),
    ("pillager", "Inventory:[]", ""),
    ("pufferfish", "PuffState:0", ""),
    ("rabbit", "MoreCarrotTicks:0,RabbitType:0", ""),
    ("ravager", "AttackTick:0,RoarTick:0,StunTick:0", ""),
    ("salmon", "type:medium", ""),
    ("sheep", "Color:0b,Sheared:0b", ""),
    ("shulker", "AttachFace:0b,Color:16b,Peek:0b", ""),
    ("skeleton", "StrayConversionTime:-1", ""),
    ("skeleton_horse", "SkeletonTrap:0b,SkeletonTrapTime:0", ""),
    ("snow_golem", "Pumpkin:1b", ""),
    ("trader_llama", "DespawnDelay:47999", ""),
    ("turtle", "has_egg:0b,home_pos:[I;0,0,0]", ""),
    ("vex", "", "life_ticks:0,bound_pos:[I;0,0,0],owner:[I;0,0,0,0]"),
    (
        "villager",
        "FoodLevel:0b,Gossips:[],Inventory:[],LastGossipDecay:0L,LastRestock:0L,RestocksToday:0,Xp:0,\
         VillagerData:{type:'minecraft:plains',profession:'minecraft:none',level:1}",
        "Offers:{},AssignProfessionWhenSpawned:0b",
    ),
    ("vindicator", "", "Johnny:0b"),
    ("wandering_trader", "DespawnDelay:0,Inventory:[]", "Offers:{},wander_target:[I;0,0,0]"),
    ("warden", "anger:{suspects:[]},listener:{selector:{tick:-1L},event_delay:0}", ""),
    ("wither", "Invul:0", ""),
    ("zombie_villager", "ConversionTime:-1,Xp:0,VillagerData:{type:'minecraft:plains',profession:'minecraft:none',level:1}", "Gossips:[],Offers:{},ConversionPlayer:[I;0,0,0,0]"),
    // What is not alive ---------------------------------------------------------------------------
    ("area_effect_cloud", "Age:0,Duration:-1,DurationOnUse:0,Radius:3f,RadiusOnUse:0f,RadiusPerTick:0f,ReapplicationDelay:20,WaitTime:20", "potion_contents:{},potion_duration_scale:1f,Owner:[I;0,0,0,0],custom_particle:{}"),
    ("arrow spectral_arrow trident", "PierceLevel:0b,crit:0b,damage:2d,inGround:0b,life:0s,pickup:0b,shake:0b", "weapon:{},inBlockState:{}"),
    ("arrow", "SoundEvent:'minecraft:entity.arrow.hit',item:{id:'minecraft:arrow',count:1}", ""),
    ("spectral_arrow", "Duration:200,SoundEvent:'minecraft:entity.arrow.hit',item:{id:'minecraft:spectral_arrow',count:1}", ""),
    ("trident", "DealtDamage:0b,SoundEvent:'minecraft:item.trident.hit_ground',item:{id:'minecraft:trident',count:1}", ""),
    (
        "arrow breeze_wind_charge dragon_fireball egg ender_pearl experience_bottle fireball firework_rocket lingering_potion llama_spit shulker_bullet \
         small_fireball snowball spectral_arrow splash_potion trident wind_charge wither_skull",
        "HasBeenShot:0b",
        "LeftOwner:0b,Owner:[I;0,0,0,0]",
    ),
    ("breeze_wind_charge dragon_fireball fireball small_fireball wind_charge wither_skull", "acceleration_power:0.1d", ""),
    ("egg", "Item:{id:'minecraft:egg',count:1}", ""),
    ("ender_pearl", "Item:{id:'minecraft:ender_pearl',count:1}", ""),
    ("experience_bottle", "Item:{id:'minecraft:experience_bottle',count:1}", ""),
    ("eye_of_ender", "Item:{id:'minecraft:ender_eye',count:1}", ""),
    ("fireball small_fireball", "Item:{id:'minecraft:fire_charge',count:1}", ""),
    ("fireball", "ExplosionPower:1b", ""),
    ("lingering_potion", "Item:{id:'minecraft:lingering_potion',count:1}", ""),
    ("splash_potion", "Item:{id:'minecraft:splash_potion',count:1}", ""),
    ("snowball", "Item:{id:'minecraft:snowball',count:1}", ""),
    ("wither_skull", "dangerous:0b", ""),
    ("shulker_bullet", "Steps:0,TXD:0d,TYD:0d,TZD:0d", "Target:[I;0,0,0,0],Dir:0"),
    ("firework_rocket", "Life:0,LifeTime:0,ShotAtAngle:0b,FireworksItem:{id:'minecraft:firework_rocket',count:1}", ""),
    ("block_display item_display text_display", DISPLAY, "start_interpolation:0,brightness:{}"),
    ("block_display", "block_state:{Name:'minecraft:air'}", ""),
    ("item_display", "item_display:none", "item:{}"),
    ("text_display", "alignment:center,background:1073741824,default_background:0b,line_width:200,see_through:0b,shadow:0b,text:'',text_opacity:-1b", ""),
    ("end_crystal", "ShowBottom:1b", "beam_target:[I;0,0,0]"),
    ("evoker_fangs", "Warmup:0", "Owner:[I;0,0,0,0]"),
    ("experience_orb", "Age:0s,Count:1,Health:5s,Value:0", ""),
    (
        "falling_block",
        "BlockState:{Name:'minecraft:sand'},CancelDrop:0b,DropItem:1b,FallHurtAmount:0f,FallHurtMax:40,HurtEntities:0b,Time:0",
        "TileEntityData:{}",
    ),
    ("item", "Age:0s,Health:5s,PickupDelay:0s,Item:{}", "Owner:[I;0,0,0,0],Thrower:[I;0,0,0,0]"),
    ("interaction", "width:1f,height:1f,response:0b", "attack:{},interaction:{}"),
    ("glow_item_frame item_frame", "Facing:0b,Fixed:0b,Invisible:0b,ItemDropChance:1f,ItemRotation:0b,block_pos:[I;0,0,0]", "Item:{}"),
    ("leash_knot", "", ""),
    ("painting", "block_pos:[I;0,0,0],facing:0b,variant:'minecraft:alban'", ""),
    ("ominous_item_spawner", "spawn_item_after_ticks:0L", "item:{}"),
    ("tnt", "fuse:80s,block_state:{Name:'minecraft:tnt',Properties:{unstable:'false'}}", "explosion_power:4f,owner:[I;0,0,0,0]"),
    (
        "chest_minecart command_block_minecart furnace_minecart hopper_minecart minecart spawner_minecart tnt_minecart",
        "FlippedRotation:0b,HasTicked:0b",
        "DisplayState:{},DisplayOffset:0",
    ),
    ("chest_minecart hopper_minecart", "Items:[]", "LootTable:'minecraft:',LootTableSeed:0L"),
    ("hopper_minecart", "Enabled:1b", ""),
    ("command_block_minecart", "Command:'',SuccessCount:0,TrackOutput:1b,UpdateLastExecution:1b", "LastOutput:{},LastExecution:0L"),
    ("furnace_minecart", "Fuel:0s,PushX:0d,PushZ:0d", ""),
    ("tnt_minecart", "fuse:-1", "explosion_power:4f,explosion_speed_factor:1f"),
    (
        "spawner_minecart",
        "Delay:20s,MaxNearbyEntities:6s,MaxSpawnDelay:800s,MinSpawnDelay:200s,RequiredPlayerRange:16s,SpawnCount:4s,SpawnPotentials:[{weight:1,data:{entity:{}}}],SpawnRange:4s",
        "SpawnData:{}",
    ),
];

/// Keys the structs of entities hold; never kept as NBT.
const LIVE: &[&str] = &[
    "Pos", "Motion", "Rotation", "UUID", "id", "Dimension", "Passengers", "Tags", "OnGround", "Fire", "Health", "HurtTime", "HurtByTimestamp", "DeathTime",
    "attributes", "active_effects", "equipment", "Brain", "Age", "InLove", "LoveCause", "ForcedAge", "variant", "Variant", "Type", "type", "RabbitType", "Color",
    "CollarColor", "Sheared", "sheared", "Pumpkin", "Size", "AngerTime", "powered", "ignited", "EggLayTime", "PlayerCreated", "IsBaby", "Temper",
    "DragonPhase", "DragonDeathTime", "Tame", "Owner", "AngryAt", "Sitting", "ChestedHorse", "Items", "Strength", "Trusting", "GotFish", "carriedBlockState", "ConversionTime", "ConversionPlayer",
    "stew_effects", "VillagerData", "Xp", "Gossips", "Offers", "FoodLevel", "LastRestock",
    "LastGossipDecay", "RestocksToday", "NoAI", "PersistenceRequired", "life_ticks", "Lifetime", "DespawnDelay", "leash", "home_pos", "home_radius",
];
/// Of [`LIVE`], what structs of things that are not alive leave to their NBT.
const NOT_LIVE_FOR_THINGS: &[&str] = &["variant", "Type", "type", "Color", "Owner", "Sitting", "attributes", "active_effects"];

pub struct Schema {
    /// What a new entity of the kind saves.
    pub defaults: Compound,
    /// Keys only saved when set, with a value of their type.
    optional: Compound,
    pub living: bool,
}

pub fn is_mob(d: &atomic_data::EntityTypeDef) -> bool {
    d.flags & atomic_data::entity_flags::MOB != 0 || d.name == "armor_stand"
}

pub fn schema(kind: &str) -> &'static Schema {
    static S: OnceLock<FxHashMap<&'static str, Schema>> = OnceLock::new();
    let all = S.get_or_init(|| {
        let mut out = FxHashMap::default();
        for d in atomic_data::ENTITY_TYPES.iter() {
            let living = is_mob(d);
            let mut s = Schema { defaults: Compound::new(), optional: Compound::new(), living };
            let add = |c: &mut Compound, t: &str| {
                let p = parse_snbt_compound(&format!("{{{t}}}")).unwrap_or_else(|e| panic!("schema of {}: {e} in {t}", d.name));
                p.0.into_iter().for_each(|(k, v)| {
                    c.put(k, v);
                });
            };
            add(&mut s.defaults, ENTITY);
            add(&mut s.optional, ENTITY_OPT);
            if living {
                add(&mut s.defaults, LIVING);
            }
            if living && d.name != "armor_stand" {
                add(&mut s.defaults, MOB);
                add(&mut s.optional, MOB_OPT);
            }
            let is = |names: &str| names.split(' ').any(|n| n == d.name);
            if is(KINDS[0].0) || matches!(d.name, "dolphin" | "squid" | "glow_squid" | "villager" | "wandering_trader") {
                add(&mut s.defaults, AGEABLE);
            }
            for (names, always, set) in KINDS.iter().filter(|k| is(k.0)) {
                let _ = names;
                add(&mut s.defaults, always);
                add(&mut s.optional, set);
            }
            if d.name.ends_with("_chest_boat") || d.name.ends_with("_chest_raft") {
                add(&mut s.defaults, "Items:[]");
                add(&mut s.optional, "LootTable:'minecraft:',LootTableSeed:0L");
            }
            if d.name.ends_with("_boat") || d.name.ends_with("_raft") {
                add(&mut s.optional, "leash:{}");
            }
            // Water animals and the like hold their breath differently.
            match d.name {
                "axolotl" => add(&mut s.defaults, "Air:6000s"),
                "dolphin" => add(&mut s.defaults, "Air:4800s"),
                "camel" => add(&mut s.defaults, "Tame:1b"),
                _ => {}
            }
            out.insert(d.name, s);
        }
        out
    });
    all.get(kind).unwrap_or_else(|| &all["pig"])
}

/// A value read for `key`, in the type and spelling it is saved with.
fn normal(key: &str, like: &Tag, v: &Tag) -> Tag {
    if matches!(key, "Item" | "item" | "FireworksItem" | "weapon") {
        return v.as_compound().and_then(item_from_nbt).map_or(Tag::Compound(Compound::new()), |s| Tag::Compound(item_nbt(&s)));
    }
    if matches!(key, "block_state" | "DisplayState" | "BlockState" | "inBlockState") {
        return v.as_compound().and_then(block_state_from_nbt).map_or_else(|| like.clone(), |s| Tag::Compound(block_state_nbt(s)));
    }
    let n = v.as_f64();
    match (like, n) {
        (Tag::Byte(_), Some(n)) => Tag::Byte(n as i64 as i8),
        (Tag::Short(_), Some(n)) => Tag::Short(n as i64 as i16),
        (Tag::Int(_), Some(n)) => Tag::Int(n as i32),
        (Tag::Long(_), Some(n)) => Tag::Long(if let Tag::Long(l) = v { *l } else { n as i64 }),
        (Tag::Float(_), Some(n)) => Tag::Float(n as f32),
        (Tag::Double(_), Some(n)) => Tag::Double(n),
        (Tag::String(d), _) => match v {
            Tag::String(s) if d.starts_with("minecraft:") && !s.contains(':') => Tag::String(format!("minecraft:{s}")),
            _ => v.clone(),
        },
        (Tag::List(_), _) if matches!(key, "Inventory" | "Items") => match v {
            Tag::List(l) => Tag::List(l.iter().filter_map(Tag::as_compound).filter_map(item_from_nbt).map(|s| Tag::Compound(item_nbt(&s))).collect()),
            _ => like.clone(),
        },
        (Tag::Compound(d), _) if key == "transformation" || key == "VillagerData" => {
            let mut c = d.clone();
            if let Tag::Compound(n) = v {
                for (k, x) in &n.0 {
                    let x = d.get(k).map_or_else(|| x.clone(), |like| normal(k, like, x));
                    c.put(k.clone(), x);
                }
            }
            Tag::Compound(c)
        }
        _ => named(key, v),
    }
}

/// Ids somewhere inside a value get their namespace.
fn named(key: &str, v: &Tag) -> Tag {
    match v {
        Tag::String(s) if matches!(key, "id" | "potion" | "Name" | "LootTable") && !s.contains(':') => Tag::String(format!("minecraft:{s}")),
        Tag::Compound(c) => Tag::Compound(Compound(c.0.iter().map(|(k, v)| (k.clone(), named(k, v))).collect(), c.1)),
        Tag::List(l) => Tag::List(l.iter().map(|v| named(key, v)).collect()),
        _ => v.clone(),
    }
}

/// The part of `nbt` this kind knows but no struct holds, without defaults.
pub fn keep(kind: &str, nbt: &Compound) -> Option<Box<Compound>> {
    let s = schema(kind);
    let mut out = Compound::new();
    for (k, v) in &nbt.0 {
        let live = LIVE.contains(&k.as_str()) && (s.living || !NOT_LIVE_FOR_THINGS.contains(&k.as_str())) && !(s.living && k == "OnGround");
        if live || s.living && k == "CustomName" {
            continue;
        }
        if s.living && matches!(k.as_str(), "CustomNameVisible" | "Silent" | "NoGravity" | "Glowing" | "Invulnerable") {
            continue;
        }
        let Some(like) = s.defaults.get(k).or_else(|| s.optional.get(k)) else { continue };
        let mut v = normal(k, like, v);
        if let ("item_frame" | "glow_item_frame", "Item", Tag::Compound(c)) = (kind, k.as_str(), &mut v) {
            // setItem takes one of them.
            if c.get("count").is_some() {
                c.put("count", Tag::Int(1));
            }
        }
        let off = matches!(like, Tag::Byte(0)) && v == Tag::Byte(0);
        if s.defaults.get(k) != Some(&v) && !(off && s.optional.get(k).is_some()) {
            out.put(k.clone(), v);
        }
    }
    (!out.is_empty()).then(|| Box::new(out))
}

fn doubles(v: [f64; 3]) -> Tag {
    Tag::List(v.iter().map(|x| Tag::Double(*x)).collect())
}

pub fn flag(c: &Compound, k: &str) -> bool {
    c.get(k).and_then(Tag::as_f64).is_some_and(|v| v != 0.0)
}

pub(crate) fn uuid_from(t: Option<&Tag>) -> Option<Uuid> {
    let Some(Tag::IntArray(a)) = t else { return None };
    (a.len() == 4).then(|| Uuid::from_u128(a.iter().fold(0u128, |u, v| u << 32 | *v as u32 as u128)))
}

/// The lists of entities are nearly always in the order of their ids. There can be hundreds of thousands in one, and
/// saving asks for each of them.
pub(super) fn by_id<T>(l: &[T], id: i32, of: impl Fn(&T) -> i32) -> Option<&T> {
    in_order(l, id, &of).or_else(|| anywhere(l, id, &of))
}

/// The one with an id, if it is where it would be in order.
pub(super) fn in_order<T>(l: &[T], id: i32, of: impl Fn(&T) -> i32) -> Option<&T> {
    l.binary_search_by_key(&id, of).ok().map(|i| &l[i])
}

pub(super) fn anywhere<T>(l: &[T], id: i32, of: impl Fn(&T) -> i32) -> Option<&T> {
    l.iter().find(|e| of(e) == id)
}

/// The tags in the NBT of an entity.
pub(super) fn tags_in(c: &Compound) -> Vec<String> {
    match c.get("Tags") {
        Some(Tag::List(l)) => l.iter().filter_map(Tag::as_str).map(str::to_string).collect(),
        _ => Vec::new(),
    }
}

impl TenantInner {
    pub(crate) fn mob(&self, id: i32) -> Option<&WorldMob> {
        by_id(&self.mobs, id, |m| m.entity_id)
    }

    /// Like [`Self::extra_nbt`], without looking for it in lists it cannot be in.
    pub fn extra_nbt_of(&self, kind: EntityKind, id: i32) -> Option<&Compound> {
        match (self.extras.get(&id), kind) {
            (Some(c), _) => Some(c),
            (None, EntityKind::Generic) => by_id(&self.generic_entities, id, |e| e.entity_id)?.nbt.as_deref(),
            (None, EntityKind::Mob) => self.mob(id)?.keep.as_ref()?.nbt.as_deref(),
            _ => None,
        }
    }

    /// What is kept as NBT for an entity.
    pub fn extra_nbt(&self, id: i32) -> Option<&Compound> {
        if let Some(c) = self.extras.get(&id) {
            return Some(c);
        }
        if let Some(e) = self.generic_entities.iter().find(|e| e.entity_id == id) {
            return e.nbt.as_deref();
        }
        self.mobs.iter().find(|m| m.entity_id == id)?.keep.as_ref()?.nbt.as_deref()
    }

    /// Forget the NBT of entities that are gone.
    pub fn tidy_extras(&mut self) {
        if self.extras.is_empty() {
            return;
        }
        let mut alive: rustc_hash::FxHashSet<i32> = self.vehicles.iter().map(|e| e.entity_id).collect();
        alive.extend(self.dropped_items.iter().map(|e| e.entity_id));
        alive.extend(self.primed_tnts.iter().map(|e| e.entity_id));
        alive.extend(self.falling_blocks.iter().map(|e| e.entity_id));
        alive.extend(self.xp_orbs.iter().map(|e| e.entity_id));
        alive.extend(self.arrows.iter().map(|e| e.entity_id));
        self.extras.retain(|k, _| alive.contains(k));
    }

    pub fn tags_of(&self, id: i32) -> Vec<String> {
        self.extra_nbt(id).map_or_else(Vec::new, tags_in)
    }

    /// `Entity.saveWithoutId`; in short form (for saving) without defaults.
    pub fn entity_nbt(&self, e: &EntityView, short: bool) -> Compound {
        let s = schema(e.type_name);
        let mut c = s.defaults.clone();
        if let Some(x) = self.extra_nbt_of(e.kind, e.eid) {
            x.0.iter().for_each(|(k, v)| {
                c.put(k.clone(), v.clone());
            });
        }
        c.put("Pos", doubles([e.pos.0, e.pos.1, e.pos.2]));
        c.put("UUID", uuid_tag(e.uuid));
        self.put_live(&mut c, e);
        if let Some(t) = self.leash_tag(e.eid) {
            c.put("leash", t);
        }
        if let Some(x) = self.portals.crossings.get(&e.eid).filter(|x| x.cooldown > 0) {
            c.put("PortalCooldown", Tag::Int(x.cooldown));
        }
        if short {
            c.0.retain(|(k, v)| s.defaults.get(k) != Some(v));
        }
        let riders: Vec<Tag> = self
            .riding
            .passengers(e.eid)
            .iter()
            .filter(|p| !self.players.contains_key(p))
            .filter_map(|p| self.entity_view(*p))
            .map(|v| {
                let mut n = Compound::new();
                n.put("id", Tag::String(format!("minecraft:{}", v.type_name)));
                n.0.extend(self.entity_nbt(&v, short).0);
                Tag::Compound(n)
            })
            .collect();
        if !riders.is_empty() {
            c.put("Passengers", Tag::List(riders));
        }
        c
    }

    fn put_live(&self, c: &mut Compound, e: &EntityView) {
        let moving = |c: &mut Compound, v: [f64; 3], ground: bool| {
            c.put("Motion", doubles(v));
            c.put("OnGround", Tag::Byte(ground as i8));
        };
        let turn = |c: &mut Compound, yaw: f32, pitch: f32| {
            c.put("Rotation", Tag::List(vec![Tag::Float(yaw), Tag::Float(pitch)]));
        };
        match e.kind {
            EntityKind::Player => {
                if let Some(p) = self.players.get(&e.eid) {
                    save_player(p, c);
                }
            }
            EntityKind::Mob => {
                if let Some(m) = self.mob(e.eid) {
                    save_mob(m, c, self.meta.world_age);
                    if let Some(w) = crate::mob::warden::state(m) {
                        c.put("anger", w.save(self));
                        c.put("listener", super::sculk::ears_nbt(Some(&w.ears)));
                    }
                }
            }
            EntityKind::Item => {
                let Some(i) = by_id(&self.dropped_items, e.eid, |i| i.entity_id) else { return };
                moving(c, [i.vx, i.vy, i.vz], i.on_ground);
                c.put("fall_distance", Tag::Double(i.fall_distance));
                c.put("Age", Tag::Short(i.age_ticks));
                c.put("Health", Tag::Short(i.health));
                if i.fire > 0 {
                    c.put("Fire", Tag::Short(i.fire));
                }
                c.put("PickupDelay", Tag::Short(i.pickup_delay as i16));
                c.put("Item", Tag::Compound(item_nbt(&i.item)));
            }
            EntityKind::Tnt => {
                let Some(t) = by_id(&self.primed_tnts, e.eid, |t| t.entity_id) else { return };
                moving(c, [t.vx, t.vy, t.vz], t.on_ground);
                c.put("fall_distance", Tag::Double(t.fall_distance));
                c.put("fuse", Tag::Short(t.fuse_ticks as i16));
            }
            EntityKind::FallingBlock => {
                let Some(f) = by_id(&self.falling_blocks, e.eid, |f| f.entity_id) else { return };
                moving(c, [f.vx, f.vy, f.vz], f.on_ground);
                c.put("fall_distance", Tag::Double(f.fall_distance));
                c.put("BlockState", Tag::Compound(block_state_nbt(f.state)));
                c.put("Time", Tag::Int(f.time as i32));
                c.put("DropItem", Tag::Byte(f.drop_item as i8));
            }
            EntityKind::XpOrb => {
                let Some(o) = by_id(&self.xp_orbs, e.eid, |o| o.entity_id) else { return };
                moving(c, [o.vx, o.vy, o.vz], o.on_ground);
                c.put("fall_distance", Tag::Double(o.fall_distance));
                c.put("Health", Tag::Short(o.health));
                c.put("Age", Tag::Short(o.age));
                c.put("Value", Tag::Int(o.value));
                c.put("Count", Tag::Int(o.count));
            }
            EntityKind::Projectile => {
                let Some(a) = by_id(&self.arrows, e.eid, |a| a.entity_id) else { return };
                moving(c, [a.vx, a.vy, a.vz], false);
                turn(c, a.yaw, a.pitch);
                c.put("HasBeenShot", Tag::Byte((a.age_ticks > 0) as i8));
                // Without an owner there is nobody to leave.
                if a.left_owner || a.age_ticks > 0 && a.shooter_id < 0 {
                    c.put("LeftOwner", Tag::Byte(1));
                }
                let burns = matches!(a.kind, ProjectileKind::Fireball { .. } | ProjectileKind::SmallFireball) && a.age_ticks > 0;
                if a.fire || burns {
                    c.put("Fire", Tag::Short(if a.fire { 100 } else { 20 }));
                }
                if a.kind.is_arrow_like() {
                    c.put("life", Tag::Short(a.life as i16));
                    c.put("shake", Tag::Byte(a.shake as i8));
                    c.put("inGround", Tag::Byte(a.in_ground as i8));
                    c.put("pickup", Tag::Byte(a.pickup as i8));
                    c.put("damage", Tag::Double(a.damage as f64));
                    c.put("crit", Tag::Byte(a.crit as i8));
                    if let ProjectileKind::Arrow { pierce_left, .. } = a.kind {
                        c.put("PierceLevel", Tag::Byte(pierce_left as i8));
                    } else {
                        c.put("DealtDamage", Tag::Byte(a.dealt as i8));
                    }
                }
                let key = if a.kind.is_arrow_like() { "item" } else { "Item" };
                if !a.item.is_empty() {
                    c.put(key, Tag::Compound(item_nbt(&a.item)));
                }
                if let ProjectileKind::Fireball { power } = a.kind {
                    c.put("ExplosionPower", Tag::Byte(power as i8));
                }
                if let ProjectileKind::WitherSkull { blue } = a.kind {
                    c.put("dangerous", Tag::Byte(blue as i8));
                }
                if a.kind.flies() {
                    c.put("acceleration_power", Tag::Double(a.power));
                }
                let owner = self.players.get(&a.shooter_id).map(|p| p.uuid).or_else(|| self.mobs.iter().find(|m| m.entity_id == a.shooter_id).map(|m| m.uuid));
                let owner = owner.or(a.owner);
                if let Some(u) = owner {
                    c.put("Owner", uuid_tag(u));
                }
                if let ProjectileKind::ShulkerBullet { target, dir, steps, d } = a.kind {
                    c.put("Steps", Tag::Int(steps as i32));
                    for (k, v) in ["TXD", "TYD", "TZD"].iter().zip(d) {
                        c.put(*k, Tag::Double(v));
                    }
                    if dir >= 0 {
                        c.put("Dir", Tag::Byte(dir));
                    }
                    let who = self.players.get(&target).map(|p| p.uuid).or_else(|| self.mobs.iter().find(|m| m.entity_id == target).map(|m| m.uuid));
                    if let Some(u) = who {
                        c.put("Target", uuid_tag(u));
                    }
                }
            }
            EntityKind::Vehicle => {
                let Some(v) = by_id(&self.vehicles, e.eid, |v| v.entity_id) else { return };
                moving(c, [v.vx, v.vy, v.vz], v.phys.on_ground);
                turn(c, v.yaw, v.pitch);
                if let Some(items) = v.container.as_deref().filter(|_| c.get("LootTable").is_none()) {
                    c.put("Items", items_with_slots(items));
                } else if v.container.is_none() {
                    c.remove("Items");
                }
                if v.kind == VehicleKind::FurnaceMinecart {
                    c.put("Fuel", Tag::Short(v.phys.fuel as i16));
                    c.put("PushX", Tag::Double(v.phys.push[0]));
                    c.put("PushZ", Tag::Double(v.phys.push[1]));
                }
                if super::minecart::is_cart(v) {
                    c.put("FlippedRotation", Tag::Byte(v.phys.flipped as i8));
                    c.put("fall_distance", Tag::Double(v.phys.fall));
                }
                if v.kind == VehicleKind::HopperMinecart {
                    c.put("Enabled", Tag::Byte(v.enabled as i8));
                }
            }
            EntityKind::Generic => {
                let Some(g) = by_id(&self.generic_entities, e.eid, |x| x.entity_id) else { return };
                turn(c, g.yaw, g.pitch);
                c.put("Motion", doubles(g.vel));
                if let Some(h) = self.hooks.iter().find(|h| h.id == e.eid) {
                    c.put("OnGround", Tag::Byte(h.on_ground as i8));
                }
                c.remove("Attached");
                if c.get("block_pos").is_some() {
                    // The block it hangs at
                    let d = hang_dir(c);
                    let at = [e.pos.0, e.pos.1, e.pos.2].iter().zip(d).map(|(v, d)| (v + d as f64 * 0.4).floor() as i32).collect();
                    c.put("block_pos", Tag::IntArray(at));
                }
            }
        }
    }
}

/// The way a frame or painting faces.
fn hang_dir(c: &Compound) -> [i32; 3] {
    if let Some(f) = c.get("Facing").and_then(Tag::as_f64) {
        return [[0, -1, 0], [0, 1, 0], [0, 0, -1], [0, 0, 1], [-1, 0, 0], [1, 0, 0]][f as usize % 6];
    }
    // Paintings: 2D data value
    let f = c.get("facing").and_then(Tag::as_f64).unwrap_or(0.0);
    [[0, 0, 1], [-1, 0, 0], [0, 0, -1], [1, 0, 0]][f as usize % 4]
}

/// `BlockAttachedEntity.recalculateBoundingBox`: position and rotation of something hung up at a block.
fn hang(kind: &str, block: [i32; 3], c: &Compound) -> ([f64; 3], f32, f32) {
    let mid = block.map(|v| v as f64 + 0.5);
    if kind == "leash_knot" {
        return ([mid[0], block[1] as f64 + 0.375, mid[2]], 0.0, 0.0);
    }
    let d = hang_dir(c);
    let mut p = [0, 1, 2].map(|i| mid[i] - d[i] as f64 * 0.46875);
    if kind == "painting" {
        let v = c.get("variant").and_then(Tag::as_str).unwrap_or("alban").trim_start_matches("minecraft:");
        let (w, h) = painting_size(v);
        let off = |n: i32| if n % 2 == 0 { 0.5 } else { 0.0 };
        // Towards the counterclockwise side
        let ccw = [d[2] as f64, 0.0, -d[0] as f64];
        p = [p[0] + ccw[0] * off(w), p[1] + off(h), p[2] + ccw[2] * off(w)];
    }
    let (yaw, pitch) = if d[1] != 0 {
        (0.0, -90.0 * d[1] as f32)
    } else {
        ([(0, 1), (-1, 0), (0, -1), (1, 0)].iter().position(|x| *x == (d[0], d[2])).unwrap_or(0) as f32 * 90.0, 0.0)
    };
    (p, yaw, pitch)
}

/// Blocks a painting covers.
pub fn painting_size(variant: &str) -> (i32, i32) {
    let p = atomic_world::vdata::get(&format!("painting_variant/{variant}"));
    let n = |k: &str| p.and_then(|p| p[k].as_i64()).unwrap_or(1) as i32;
    (n("width"), n("height"))
}

fn attributes_tag(l: &[at::AttrOverride], h: at::AttrHolder) -> Tag {
    let list = l.iter().map(|a| {
        let mut o = Compound::new();
        o.put("id", Tag::String(format!("minecraft:{}", at::ATTRIBUTES[a.attr as usize].0)));
        o.put("base", Tag::Double(a.base.unwrap_or_else(|| at::default_base(h, a.attr))));
        // AttributeInstance.pack leaves out transient ones.
        const TRANSIENT: [&str; 8] = ["baby", "evil", "attacking", "sprinting", "powder_snow", "covered", "drinking", "suffocating"];
        let kept = || a.modifiers.iter().filter(|m| m.id.strip_prefix("minecraft:").is_none_or(|n| !TRANSIENT.contains(&n)));
        if kept().next().is_some() {
            let ms = kept().map(|m| {
                let mut o = Compound::new();
                o.put("id", Tag::String(m.id.clone()));
                o.put("amount", Tag::Double(m.amount));
                let op = match m.op {
                    at::Op::AddValue => "add_value",
                    at::Op::AddMultipliedBase => "add_multiplied_base",
                    at::Op::AddMultipliedTotal => "add_multiplied_total",
                };
                o.put("operation", Tag::String(op.into()));
                Tag::Compound(o)
            });
            o.put("modifiers", Tag::List(ms.collect()));
        }
        Tag::Compound(o)
    });
    Tag::List(list.collect())
}

/// `LivingEntity.activeEffects` as saved.
pub fn effects_tag(fx: &crate::combat::ActiveEffects) -> Tag {
    effects_list(&fx.list)
}

pub fn effects_list(l: &[crate::combat::ActiveEffect]) -> Tag {
    use crate::combat::effect_flag as f;
    let list = l.iter().map(|e| {
        let mut o = Compound::new();
        let def = atomic_data::STATUS_EFFECTS.iter().find(|d| d.id == e.effect_id);
        o.put("id", Tag::String(format!("minecraft:{}", def.map_or("", |d| d.name))));
        if e.amplifier > 0 {
            o.put("amplifier", Tag::Byte(e.amplifier as i8));
        }
        if e.duration_ticks != 0 {
            o.put("duration", Tag::Int(e.duration_ticks));
        }
        if e.flags & f::AMBIENT != 0 {
            o.put("ambient", Tag::Byte(1));
        }
        if e.flags & f::VISIBLE == 0 {
            o.put("show_particles", Tag::Byte(0));
        }
        o.put("show_icon", Tag::Byte((e.flags & f::ICON != 0) as i8));
        Tag::Compound(o)
    });
    Tag::List(list.collect())
}

/// Read effects without adding what they do to attributes: that is saved with the attributes.
pub fn load_effects(t: Option<&Tag>, fx: &mut crate::combat::ActiveEffects) {
    for e in read_effects(t) {
        fx.add_with(e.effect_id, e.amplifier, e.duration_ticks, e.flags | crate::combat::effect_flag::LOADED);
    }
}

/// `MobEffectInstance.CODEC` of a list
pub fn read_effects(t: Option<&Tag>) -> Vec<crate::combat::ActiveEffect> {
    use crate::combat::effect_flag as f;
    let Some(Tag::List(l)) = t else { return Vec::new() };
    let read = |e: &Compound| {
        let def = atomic_data::status_effect_by_name(e.get("id")?.as_str()?.trim_start_matches("minecraft:"))?;
        let n = |k: &str, d: f64| e.get(k).and_then(Tag::as_f64).unwrap_or(d);
        let seen = n("show_particles", 1.0) != 0.0;
        let icon = n("show_icon", seen as i32 as f64) != 0.0;
        let flags = (n("ambient", 0.0) != 0.0) as u8 * f::AMBIENT | seen as u8 * f::VISIBLE | icon as u8 * f::ICON;
        Some(crate::combat::ActiveEffect { effect_id: def.id, amplifier: n("amplifier", 0.0) as u8, duration_ticks: n("duration", 0.0) as i32, flags })
    };
    l.iter().filter_map(Tag::as_compound).filter_map(read).collect()
}

/// Attributes a new mob of a kind has touched already.
fn touched(kind: &str) -> &'static [u8] {
    use at::attr;
    match kind {
        "drowned" | "husk" | "piglin" | "zombie" | "zombie_villager" | "zombified_piglin" => &[attr::MOVEMENT_SPEED],
        "rabbit" => &[attr::ATTACK_DAMAGE],
        _ => &[],
    }
}

/// Instances in the `AttributeMap` of a mob, without the modifiers of its gear.
pub fn mob_instances(m: &WorldMob) -> Vec<at::AttrOverride> {
    let mut l = match &m.ext {
        Some(e) => at::with_effect_modifiers(&e.attributes, &e.effects.applied()),
        None => Vec::new(),
    };
    for a in touched(m.def().name) {
        at::get_mut(&mut l, *a);
    }
    // setTame(false) sets the health of a wild one.
    if m.def().name == "wolf" && !m.tame() {
        at::get_mut(&mut l, at::attr::MAX_HEALTH);
    }
    // removeFrost looks at the speed every tick
    if m.ai.as_ref().is_some_and(|a| a.tick_count > 0) && m.def().name != "ender_dragon" {
        at::get_mut(&mut l, at::attr::MOVEMENT_SPEED);
    }
    if let Some(e) = &m.equipment {
        let mut worn = Vec::new();
        super::equipment::add_modifiers(&mut worn, &e[..]);
        let h = at::AttrHolder::Mob(m.entity_type_id);
        for o in worn.iter().filter(|o| at::has_attribute(h, o.attr)) {
            at::get_mut(&mut l, o.attr);
        }
    }
    l
}

/// `ServerPlayer.addAdditionalSaveData`
fn save_player(p: &crate::tenant::ConnectedPlayer, c: &mut Compound) {
    use at::attr;
    let v = &p.vitals;
    c.0.extend(parse_snbt_compound(&format!("{{{LIVING}}}")).unwrap_or_default().0);
    c.put("Motion", doubles(p.shoved.unwrap_or(p.moves.speed)));
    c.put("Rotation", Tag::List(vec![Tag::Float(p.yaw), Tag::Float(p.pitch)]));
    c.put("OnGround", Tag::Byte(p.on_ground as i8));
    c.put("fall_distance", Tag::Double(v.fall_distance as f64));
    c.put("Fire", Tag::Short(if v.fire_ticks > 0 { v.fire_ticks as i16 } else { -20 }));
    c.put("Air", Tag::Short(v.air_ticks));
    c.put("Health", Tag::Float(v.health));
    c.put("AbsorptionAmount", Tag::Float(v.absorption));
    c.put("FallFlying", Tag::Byte(p.is_gliding as i8));
    let mut l = at::with_effect_modifiers(&p.attributes, &v.effects.applied());
    for a in [attr::MAX_HEALTH, attr::ENTITY_INTERACTION_RANGE, attr::MOVEMENT_SPEED, attr::BLOCK_INTERACTION_RANGE, attr::WAYPOINT_TRANSMIT_RANGE] {
        at::get_mut(&mut l, a);
    }
    let gear = super::equipment::of_player(p);
    let mut worn = Vec::new();
    super::equipment::add_modifiers(&mut worn, &gear);
    for o in worn {
        at::get_mut(&mut l, o.attr);
    }
    c.put("attributes", attributes_tag(&l, at::AttrHolder::Player));
    if !v.effects.list.is_empty() {
        c.put("active_effects", effects_tag(&v.effects));
    }
    let i = |n: i32| Tag::Int(n);
    let b = |v: bool| Tag::Byte(v as i8);
    c.put("DataVersion", i(4440));
    c.put("Inventory", super::entity_nbt::inventory_nbt(&p.inventory.slots));
    let mut e = Compound::new();
    for (k, s) in gear.iter().enumerate().skip(1).filter(|(_, s)| !s.is_empty()) {
        e.put(super::equipment::SLOT_NAMES[k], Tag::Compound(item_nbt(s)));
    }
    if !e.is_empty() {
        c.put("equipment", Tag::Compound(e));
    }
    if !gear[0].is_empty() {
        c.put("SelectedItem", Tag::Compound(item_nbt(&gear[0])));
    }
    c.put("SelectedItemSlot", i(p.held_slot as i32));
    c.put("SleepTimer", Tag::Short(0));
    c.put("Score", i(0));
    c.put("XpP", Tag::Float(v.xp_progress));
    c.put("XpLevel", i(v.xp_level));
    c.put("XpTotal", i(v.xp_total));
    c.put("XpSeed", i(p.enchant_seed));
    c.put("foodLevel", i(v.food));
    c.put("foodTickTimer", i(v.regen_timer as i32));
    c.put("foodSaturationLevel", Tag::Float(v.saturation));
    c.put("foodExhaustionLevel", Tag::Float(v.exhaustion));
    c.put("EnderItems", items_with_slots(&p.inventory.ender_chest));
    c.put("playerGameType", i(p.gamemode as i32));
    c.put("Dimension", Tag::String(p.dimension.registry_name().to_string()));
    c.put("current_impulse_context_reset_grace_time", i(p.moves.grace));
    c.put("ignore_fall_damage_from_current_explosion", b(p.moves.soft));
    if let Some((at, _)) = p.moves.impulse {
        c.put("current_explosion_impact_pos", doubles(at));
    }
    c.put("seenCredits", b(p.adv.seen_credits));
    c.put("spawn_extra_particles_on_fall", b(p.moves.lands_hard));
    let mut w = Compound::new();
    w.put("ticks_since_last_warning", i(p.warned.since));
    w.put("warning_level", i(p.warned.level));
    w.put("cooldown_ticks", i(p.warned.cooldown));
    c.put("warden_spawn_tracker", Tag::Compound(w));
    let mut a = Compound::new();
    a.put("walkSpeed", Tag::Float(0.1));
    a.put("flySpeed", Tag::Float(0.05));
    a.put("flying", b(p.flying));
    a.put("instabuild", b(p.gamemode == 1));
    a.put("mayfly", b(matches!(p.gamemode, 1 | 3)));
    a.put("invulnerable", b(matches!(p.gamemode, 1 | 3)));
    a.put("mayBuild", b(p.gamemode < 2));
    c.put("abilities", Tag::Compound(a));
    if let Some(s) = &p.shoulders {
        for (k, bird) in ["ShoulderEntityLeft", "ShoulderEntityRight"].iter().zip(&s.on) {
            if let Some(b) = bird {
                c.put(*k, Tag::Compound(b.clone()));
            }
        }
    }
    if let Some((d, at)) = p.last_death {
        let mut l = Compound::new();
        l.put("pos", Tag::IntArray(vec![at.x, at.y, at.z]));
        l.put("dimension", Tag::String(d.registry_name().to_string()));
        c.put("LastDeathLocation", Tag::Compound(l));
    }
    if !p.tags.is_empty() {
        c.put("Tags", tags_tag(&p.tags));
    }
}

fn save_mob(m: &WorldMob, c: &mut Compound, now: i64) {
    let kind = m.def().name;
    let ai = m.ai.as_deref();
    let keep = m.keep.as_deref();
    c.put("Motion", doubles([m.vx, m.vy, m.vz]));
    c.put("Rotation", Tag::List(vec![Tag::Float(m.yaw), Tag::Float(m.pitch())]));
    c.put("Fire", Tag::Short(m.fire_ticks as i16));
    if let Some(a) = ai {
        c.put("OnGround", Tag::Byte(a.on_ground as i8));
        c.put("Air", Tag::Short(a.air));
        c.put("fall_distance", Tag::Double(a.fall_distance));
        if a.frozen_ticks > 0 {
            c.put("TicksFrozen", Tag::Int(a.frozen_ticks));
        }
    }
    let mut on = |k: &str, v: bool| {
        if v {
            c.put(k, Tag::Byte(1));
        }
    };
    if let Some(x) = &m.ext {
        on("CustomNameVisible", x.custom_name_visible);
        on("Silent", x.silent);
        on("NoGravity", x.no_gravity);
        on("Glowing", x.glowing);
        on("Invulnerable", x.invulnerable);
        let mob = !super::armor_stand::is_stand(m);
        on("NoAI", x.no_ai && mob);
        on("PersistenceRequired", x.persistence_required && mob);
        if let Some(n) = x.custom_name.as_ref().filter(|_| c.get("CustomName").is_none()) {
            c.put("CustomName", super::server_state::name_tag(n));
        }
        if !x.tags.is_empty() {
            c.put("Tags", tags_tag(&x.tags));
        }
        if !x.effects.list.is_empty() {
            c.put("active_effects", effects_tag(&x.effects));
        }
    }
    c.put("Health", Tag::Float(m.health));
    c.put("HurtTime", Tag::Short(m.invulnerable_ticks.saturating_sub(10) as i16));
    if let (Some((_, t)), Some(a)) = (m.last_hurt_by, ai) {
        c.put("HurtByTimestamp", Tag::Int((a.tick_count as i64 - (now - t as i64)).max(0) as i32));
    }
    c.put("attributes", attributes_tag(&mob_instances(m), at::AttrHolder::Mob(m.entity_type_id)));
    if m.equipment.as_ref().is_some_and(|e| e.iter().any(|i| !i.is_empty())) {
        let mut o = Compound::new();
        for (k, i) in m.equipment.iter().flat_map(|e| e.iter()).enumerate().filter(|(_, i)| !i.is_empty()) {
            o.put(super::equipment::SLOT_NAMES[k], Tag::Compound(item_nbt(i)));
        }
        c.put("equipment", Tag::Compound(o));
    }
    if super::armor_stand::is_stand(m) {
        super::armor_stand::save(m, c);
        return;
    }
    let known = schema(kind);
    let has = |k: &str| known.defaults.get(k).is_some();
    let mut put = |k: &str, v: Tag| {
        if has(k) {
            c.put(k, v);
        }
    };
    let b = |v: bool| Tag::Byte(v as i8);
    put("Age", Tag::Int(m.age));
    put("ForcedAge", Tag::Int(keep.map_or(0, |k| k.forced_age)));
    put("InLove", Tag::Int(m.love_ticks as i32));
    put("AngerTime", Tag::Int(m.anger_ticks as i32));
    put("Sitting", b(m.sitting));
    put("CollarColor", Tag::Byte(m.color as i8));
    put("Color", Tag::Byte(m.color as i8));
    put("IsBaby", b(m.is_baby));
    put("Variant", Tag::Int(m.variant));
    put("RabbitType", Tag::Int(m.variant));
    if !variants(kind).is_empty() {
        let n = m.variant_name();
        for k in ["variant", "Type", "type"] {
            let ns = matches!(known.defaults.get(k), Some(Tag::String(d)) if d.starts_with("minecraft:"));
            put(k, Tag::String(if ns { format!("minecraft:{n}") } else { n.to_string() }));
        }
    }
    put("EggLayTime", Tag::Int(m.egg_time));
    put("PlayerCreated", b(m.player_created));
    if let Some(a) = ai {
        put("InWaterTime", Tag::Int(if a.in_water { a.soaked } else { -1 }));
    }
    put("powered", b(m.charged));
    put("ignited", b(matches!(ai.map(|a| a.special), Some(Special::Creeper { ignited: true, .. })) || keep.is_some_and(|k| k.ignited)));
    put("Tame", b(m.tame() || kind == "camel"));
    put("Temper", Tag::Int(keep.map_or(0, |k| k.temper)));
    put("ChestedHorse", b(keep.is_some_and(|k| k.chest)));
    put("Strength", Tag::Int(m.strength() as i32));
    put("Trusting", b(keep.is_some_and(|k| k.trusting)));
    put("GotFish", b(keep.is_some_and(|k| k.got_fish)));
    put("sheared", b(keep.is_some_and(|k| k.sheared)));
    put("Pumpkin", b(!keep.is_some_and(|k| k.sheared)));
    put("ConversionTime", Tag::Int(keep.map_or(0, |k| k.converting).max(0)));
    put("Lifetime", Tag::Int(keep.map_or(0, |k| k.life)));
    put("DespawnDelay", Tag::Int(keep.map_or(0, |k| k.life)));
    if keep.is_none_or(|k| k.converting <= 0) {
        put("ConversionTime", Tag::Int(-1));
    }
    match m.extra {
        MobExtra::Sheep { sheared } => put("Sheared", b(sheared)),
        MobExtra::Slime { size } => {
            put("Size", Tag::Int(size as i32 - 1));
            if let Some(Special::Slime { on_ground }) = ai.map(|a| a.special) {
                put("wasOnGround", b(on_ground));
            }
        }
        _ => {}
    }
    super::villager::save(m, c);
    if let Some(b) = crate::mob::brain::brain(m).filter(|_| crate::mob::minds::has_mind(kind)) {
        c.put("Brain", b.save());
    }
    if let Some((p, r)) = m.home {
        c.put("home_pos", Tag::IntArray(vec![p.x, p.y, p.z]));
        c.put("home_radius", Tag::Int(r));
    }
    // What is only there when set
    if let Some(d) = crate::mob::dragon::state(m) {
        c.put("DragonPhase", Tag::Int(d.phase as i32));
        c.put("DragonDeathTime", Tag::Int(d.death_time));
    }
    if let Some(u) = crate::mob::angry::angry_at(m) {
        c.put("AngryAt", uuid_tag(u));
    }
    if let Some(u) = m.owner_uuid.filter(|_| known.optional.get("Owner").is_some()) {
        c.put("Owner", uuid_tag(u));
    }
    if kind == "allay" && !m.worn(0).is_empty() {
        c.put("CanPickUpLoot", Tag::Byte(1));
    }
    if let Some(k) = keep.filter(|k| kind == "piglin" && !k.items.is_empty()) {
        c.put("Inventory", Tag::List(k.items.iter().map(|i| Tag::Compound(item_nbt(i))).collect()));
    }
    if let (Some(u), "allay") = (m.owner_uuid, kind) {
        let one = memory("liked_player", None, uuid_tag(u));
        let more = one.as_compound().and_then(|c| c.get("memories")).and_then(Tag::as_compound).cloned().unwrap_or_default();
        if let Some(Tag::Compound(l)) = c.get_mut("Brain").and_then(|b| if let Tag::Compound(b) = b { b.get_mut("memories") } else { None }) {
            l.0.extend(more.0);
        }
    }
    if let Some(s) = crate::mob::beasts::state(m) {
        match kind {
            "armadillo" => {
                c.put("state", Tag::String(crate::mob::beasts::STATES[s.state.min(3) as usize].into()));
                c.put("scute_time", Tag::Int(s.scute));
            }
            "allay" if !s.bag.is_empty() => {
                c.put("Inventory", Tag::List(vec![Tag::Compound(item_nbt(&s.bag))]));
            }
            _ => {}
        }
    }
    if m.carried != 0 {
        c.put("carriedBlockState", Tag::Compound(block_state_nbt(m.carried)));
    }
    if let Some(Special::Turtle { home, eggs, .. }) = ai.map(|a| a.special) {
        c.put("home_pos", Tag::IntArray(vec![home.x, home.y, home.z]));
        c.put("has_egg", Tag::Byte(eggs as i8));
    }
    if let Some(h) = crate::mob::ghasts::state(m) {
        c.put("still_timeout", Tag::Int(h.still));
    }
    if let Some(Special::Fox(f)) = ai.map(|a| a.special) {
        c.put("Sleeping", Tag::Byte((f.flags & crate::mob::foxes::SLEEPS != 0) as i8));
        c.put("Crouching", Tag::Byte((f.flags & crate::mob::foxes::CROUCHES != 0) as i8));
    }
    if let Some(Special::Bee(b)) = ai.map(|a| a.special) {
        c.put("HasNectar", Tag::Byte(b.nectar as i8));
        c.put("HasStung", Tag::Byte((b.stung > 0) as i8));
        c.put("TicksSincePollination", Tag::Int(b.empty_for));
        c.put("CannotEnterHiveTicks", Tag::Int(b.stay_out));
        c.put("CropsGrownSincePollination", Tag::Int(b.crops));
        for (k, p) in [("hive_pos", b.hive), ("flower_pos", b.flower)] {
            if let Some(p) = p {
                c.put(k, Tag::IntArray(vec![p.x, p.y, p.z]));
            }
        }
    }
    if kind == "vex" {
        let life = ai.map_or(keep.map_or(0, |k| k.life), |a| if let Special::Vex { life, .. } = a.special { life } else { 0 });
        if life > 0 {
            c.put("life_ticks", Tag::Int(life));
        }
    }
    if let Some(k) = keep {
        if let Some(u) = k.love_cause.filter(|_| m.love_ticks > 0) {
            c.put("LoveCause", uuid_tag(u));
        }
        if let Some(u) = k.converter {
            c.put("ConversionPlayer", uuid_tag(u));
        }
        if k.chest {
            c.put("Items", items_with_slots(&k.items));
        }
        if !k.stew.is_empty() {
            let l = k.stew.iter().map(|(e, t)| {
                let mut o = Compound::new();
                let name = atomic_data::STATUS_EFFECTS.iter().find(|d| d.id == *e).map_or("", |d| d.name);
                o.put("id", Tag::String(format!("minecraft:{name}")));
                o.put("duration", Tag::Int(*t));
                Tag::Compound(o)
            });
            c.put("stew_effects", Tag::List(l.collect()));
        }
    }
}

/// `Brain` with one memory.
fn memory(name: &str, ttl: Option<i32>, value: Tag) -> Tag {
    let mut v = Compound::new();
    v.put("value", value);
    if let Some(t) = ttl {
        v.put("ttl", Tag::Long(t as i64));
    }
    let mut l = Compound::new();
    l.put(format!("minecraft:{name}"), Tag::Compound(v));
    let mut b = Compound::new();
    b.put("memories", Tag::Compound(l));
    Tag::Compound(b)
}

pub fn tags_tag(l: &[String]) -> Tag {
    Tag::List(hash_order(l).into_iter().map(|t| Tag::String(t.clone())).collect())
}

/// `Entity.tags` is an `ObjectOpenHashSet`: the order in which it hands out strings that went in one
/// after the other.
fn hash_order(l: &[String]) -> Vec<&String> {
    let spot = |s: &str| {
        let h = (super::nbt::java_string_hash(s) as u32).wrapping_mul(0x9E37_79B9);
        (h ^ h >> 16) as usize
    };
    let put = |t: &mut Vec<Option<usize>>, i: usize| {
        let mask = t.len() - 1;
        let mut p = spot(&l[i]) & mask;
        while t[p].is_some() {
            p = p + 1 & mask;
        }
        t[p] = Some(i);
    };
    let mut table: Vec<Option<usize>> = vec![None; 32];
    let mut n = 0;
    for i in 0..l.len() {
        if l[..i].contains(&l[i]) {
            continue;
        }
        put(&mut table, i);
        n += 1;
        if n > table.len() * 3 / 4 {
            let old = std::mem::replace(&mut table, vec![None; ((n + 1) as f64 / 0.75).ceil() as usize]);
            table = vec![None; table.len().next_power_of_two()];
            old.into_iter().rev().flatten().for_each(|i| put(&mut table, i));
        }
    }
    table.into_iter().rev().flatten().map(|i| &l[i]).collect()
}

/// `Entity.load` of a mob: everything the NBT mentions.
pub fn load_mob(mob: &mut WorldMob, nbt: &Compound) {
    let kind = mob.def().name;
    let num = |k: &str| nbt.get(k).and_then(Tag::as_f64);
    let on = |k: &str| num(k).map(|v| v != 0.0);
    if let Some(Tag::List(r)) = nbt.get("Rotation") {
        if let Some(y) = r.first().and_then(Tag::as_f64) {
            mob.yaw = y as f32;
        }
        if let Some(p) = r.get(1).and_then(Tag::as_f64) {
            mob.laid = (p % 360.0).clamp(-90.0, 90.0) as f32;
            if let Some(a) = mob.ai.as_mut() {
                a.pitch = mob.laid;
            }
        }
    }
    if let Some(Tag::List(l)) = nbt.get("Motion") {
        if l.len() == 3 {
            let v = [0, 1, 2].map(|i| l[i].as_f64().unwrap_or(0.0));
            (mob.vx, mob.vy, mob.vz) = (v[0], v[1], v[2]);
        }
    }
    // Slime.setSize: health, speed and damage follow from the size. NBT without one means the smallest.
    if let (false, MobExtra::Slime { size }) = (nbt.is_empty(), &mut mob.extra) {
        *size = (num("Size").unwrap_or(0.0) as i32 + 1).clamp(1, 127) as u8;
    }
    if let MobExtra::Slime { size } = mob.extra {
        mob.set_slime_size(size);
    }
    if let Some(l) = nbt.get("attributes") {
        load_attributes(l, &mut mob.ext_mut().attributes);
        // TamableAnimal.setTame: a wild wolf goes back to its own maximum.
        if kind == "wolf" && nbt.get("Owner").is_none() {
            at::get_mut(&mut mob.ext_mut().attributes, at::attr::MAX_HEALTH).base = None;
        }
    }
    if nbt.get("active_effects").is_some() {
        let mut fx = crate::combat::ActiveEffects::default();
        load_effects(nbt.get("active_effects"), &mut fx);
        mob.ext_mut().effects = fx;
    }
    let most = crate::mob::living::max_health(mob);
    if let Some(h) = num("Health") {
        mob.health = (h as f32).min(most);
    } else if nbt.get("attributes").is_some() {
        mob.health = most;
    }
    if kind == "bat" && !nbt.is_empty() {
        mob.sitting = num("BatFlags").unwrap_or(0.0) as i32 & 1 != 0;
    }
    if let Some(age) = num("Age") {
        mob.age = age as i32;
        let was = std::mem::replace(&mut mob.is_baby, age < 0.0);
        if was != mob.is_baby {
            crate::mob::beasts::damage_of_age(mob);
        }
    }
    if let Some(v) = on("IsBaby") {
        mob.is_baby = v;
    }
    if let Some(v) = num("InLove") {
        mob.love_ticks = v.clamp(0.0, 65535.0) as u16;
    }
    if let (Some(sh), MobExtra::Sheep { sheared }) = (on("Sheared"), &mut mob.extra) {
        *sheared = sh;
    }
    if let Some(v) = num("Color").or_else(|| num("CollarColor")) {
        mob.color = v as u8;
    }
    if let Some(v) = num("Fire") {
        mob.fire_ticks = v.clamp(0.0, 32767.0) as u16;
    }
    if kind == "ender_dragon" {
        let d = mob.keep_mut().dragon.get_or_insert_with(Default::default);
        if let Some(v) = num("DragonPhase") {
            // EnderDragonPhase.getById
            d.phase = if (0.0..=10.0).contains(&v) { v as u8 } else { 0 };
        }
        d.death_time = num("DragonDeathTime").unwrap_or(0.0) as i32;
    }
    if let Some(u) = uuid_from(nbt.get("AngryAt")) {
        mob.keep_mut().angry_at = Some(u);
    }
    if let Some(v) = num("AngerTime") {
        mob.anger_ticks = v.clamp(0.0, 32767.0) as u16;
    }
    if let Some(v) = num("EggLayTime") {
        mob.egg_time = v as i32;
    }
    if let Some(v) = num("Variant").or_else(|| num("RabbitType")) {
        mob.variant = v as i32;
        if crate::mob::habits::evil(mob) {
            // Rabbit.setVariant
            let l = &mut mob.ext_mut().attributes;
            at::get_mut(l, at::attr::ARMOR).base = Some(8.0);
            let power = &mut at::get_mut(l, at::attr::ATTACK_DAMAGE).modifiers;
            power.retain(|m| m.id != "minecraft:evil");
            power.push(at::Modifier { id: "minecraft:evil".into(), amount: 5.0, op: at::Op::AddValue });
        }
    }
    for k in ["variant", "Type", "type"] {
        if let Some(v) = nbt.get(k).and_then(Tag::as_str) {
            let v = v.trim_start_matches("minecraft:");
            mob.variant = variants(kind).iter().position(|x| *x == v).map_or(mob.variant, |i| i as i32);
        }
    }
    mob.sitting = on("Sitting").unwrap_or(mob.sitting);
    mob.charged = on("powered").unwrap_or(mob.charged);
    mob.player_created = on("PlayerCreated").unwrap_or(mob.player_created);
    if let Some(s) = nbt.get("carriedBlockState").and_then(Tag::as_compound).and_then(block_state_from_nbt) {
        mob.carried = s;
    }
    if let Some(u) = uuid_from(nbt.get("Owner")) {
        mob.owner_uuid = Some(u);
        if matches!(kind, "wolf" | "cat" | "parrot") {
            mob.extra = MobExtra::Tamed { owner_eid: -1 };
        }
    }
    if on("Tame") == Some(true) && kind != "camel" {
        mob.extra = MobExtra::Tamed { owner_eid: -1 };
    }
    if let Some(Tag::Compound(e)) = nbt.get("equipment") {
        let mut items = [ItemStack::EMPTY; 8];
        for (k, slot) in super::equipment::SLOT_NAMES.iter().enumerate() {
            if let Some(s) = e.get(slot).and_then(Tag::as_compound).and_then(item_from_nbt) {
                items[k] = s;
            }
        }
        mob.equipment = items.iter().any(|i| !i.is_empty()).then(|| Box::new(items));
    }
    super::armor_stand::load(mob, nbt);
    // Kept values of this kind
    let set = |k: &str| nbt.get(k).is_some() && schema(kind).defaults.get(k).is_some();
    if ["ForcedAge", "Trusting", "Temper", "Strength", "ConversionTime", "GotFish", "sheared", "Pumpkin", "ChestedHorse", "ignited", "Lifetime", "DespawnDelay"]
        .iter()
        .any(|k| set(k))
        || nbt.get("stew_effects").is_some()
        || nbt.get("LoveCause").is_some()
        || nbt.get("life_ticks").is_some()
    {
        let n = |k: &str| num(k).unwrap_or(0.0) as i32;
        let k = mob.keep_mut();
        k.forced_age = n("ForcedAge");
        k.trusting = n("Trusting") != 0;
        k.temper = n("Temper");
        k.strength = (n("Strength").clamp(1, 5) - 1) as u8;
        k.converting = n("ConversionTime");
        k.converter = uuid_from(nbt.get("ConversionPlayer"));
        k.love_cause = uuid_from(nbt.get("LoveCause"));
        k.got_fish = n("GotFish") != 0;
        k.sheared = n("sheared") != 0 || num("Pumpkin") == Some(0.0);
        k.ignited = n("ignited") != 0;
        k.life = match kind {
            "endermite" => n("Lifetime"),
            "vex" => n("life_ticks"),
            "trader_llama" => num("DespawnDelay").unwrap_or(47999.0) as i32,
            _ => n("DespawnDelay"),
        };
        k.chest = n("ChestedHorse") != 0;
        k.items = Vec::new();
        if k.chest {
            let size = if kind.contains("llama") { (k.strength as usize + 1) * 3 } else { 15 };
            k.items = vec![ItemStack::EMPTY; size];
            if let Some(Tag::List(l)) = nbt.get("Items") {
                for c in l.iter().filter_map(Tag::as_compound) {
                    let i = c.get("Slot").and_then(Tag::as_f64).unwrap_or(0.0) as usize;
                    // Llamas and donkeys save the slots after the saddle.
                    if let (Some(s), Some(it)) = (k.items.get_mut(i), item_from_nbt(c)) {
                        *s = it;
                    }
                }
            }
        }
        if let Some(Tag::List(l)) = nbt.get("stew_effects") {
            k.stew = l
                .iter()
                .filter_map(Tag::as_compound)
                .filter_map(|e| {
                    let d = atomic_data::status_effect_by_name(e.get("id")?.as_str()?.trim_start_matches("minecraft:"))?;
                    Some((d.id, e.get("duration").and_then(Tag::as_f64).unwrap_or(160.0) as i32))
                })
                .collect();
        }
    }
    let keys = ["NoAI", "PersistenceRequired", "Silent", "NoGravity", "Glowing", "Invulnerable", "CustomNameVisible", "CustomName", "Tags"];
    if keys.iter().any(|k| nbt.get(k).is_some()) {
        let x = mob.ext_mut();
        x.no_ai = on("NoAI").unwrap_or(x.no_ai);
        x.persistence_required = on("PersistenceRequired").unwrap_or(x.persistence_required);
        x.silent = on("Silent").unwrap_or(x.silent);
        x.no_gravity = on("NoGravity").unwrap_or(x.no_gravity);
        x.glowing = on("Glowing").unwrap_or(x.glowing);
        x.invulnerable = on("Invulnerable").unwrap_or(x.invulnerable);
        x.custom_name_visible = on("CustomNameVisible").unwrap_or(x.custom_name_visible);
        if let Some(n) = nbt.get("CustomName").filter(|n| matches!(n, Tag::String(_) | Tag::Compound(_) | Tag::List(_))) {
            x.custom_name = Some(super::server_state::raw_name(n));
        }
        if let Some(Tag::List(tags)) = nbt.get("Tags") {
            x.tags = tags.iter().filter_map(|t| t.as_str().map(str::to_string)).collect();
        }
    }
    super::villager::load(mob, nbt);
    if let (Some(v), Some(a)) = (num("InWaterTime"), mob.ai.as_mut()) {
        a.soaked = v as i32;
    }
    if kind == "goat" && mob.is_baby {
        // setAge crosses the line
        at::get_mut(&mut mob.ext_mut().attributes, at::attr::ATTACK_DAMAGE).base = Some(1.0);
    }
    if kind == "allay" {
        let liked = nbt.get("Brain").and_then(Tag::as_compound).and_then(|b| b.get("memories")).and_then(Tag::as_compound);
        if let Some(u) = liked.and_then(|l| l.get("minecraft:liked_player")).and_then(Tag::as_compound).and_then(|v| uuid_from(v.get("value"))) {
            mob.owner_uuid = Some(u);
        }
    }
    if crate::mob::minds::has_mind(kind) {
        let dim = mob.dimension;
        if let Some(k) = mob.keep.as_mut() {
            if let (Some(b), Some(t)) = (k.brain.as_mut(), nbt.get("Brain")) {
                b.load(t, dim);
            }
            if let Some(w) = k.warden.as_mut() {
                w.load(nbt.get("anger"), nbt.get("listener"));
            }
        }
    }
    if kind == "zombie_villager" {
        // startConverting
        let left = num("ConversionTime").unwrap_or(-1.0) as i32;
        if left > -1 && nbt.get("active_effects").is_none() {
            mob.ext_mut().effects.add(crate::combat::effect_id::STRENGTH, 0, left);
        }
    }
    if let (Some(Tag::IntArray(p)), Some(r)) = (nbt.get("home_pos").filter(|_| kind != "turtle" && kind != "creaking"), num("home_radius")) {
        if let [x, y, z] = p[..] {
            mob.home = Some((atomic_protocol::types::BlockPos::new(x, y, z), r as i32));
        }
    }
    let mut rest = keep(kind, nbt);
    if let (Some(r), "piglin") = (rest.as_mut(), kind) {
        if let Some(Tag::List(l)) = r.remove("Inventory") {
            mob.keep_mut().items = l.iter().filter_map(Tag::as_compound).filter_map(item_from_nbt).take(8).collect();
        }
    }
    if let Some(r) = rest.as_mut().filter(|_| super::villager::has_trade_data(kind)) {
        r.remove("Inventory");
    }
    // A turtle that is not told where it was born takes the place it is read at, which is nowhere yet.
    if kind == "turtle" && nbt.get("home_pos").is_none() {
        rest.get_or_insert_with(Default::default).put("home_pos", Tag::IntArray(vec![0; 3]));
    }
    if let (Some(r), Some(a)) = (rest.as_mut(), mob.ai.as_deref_mut()) {
        a.adopt(r);
    }
    if rest.as_ref().is_some_and(|r| !r.is_empty()) || mob.keep.as_ref().is_some_and(|k| k.nbt.is_some()) {
        mob.keep_mut().nbt = rest.filter(|r| !r.is_empty());
    }
    mob.after_load();
    // Rabbit.setVariant names the killer.
    if kind == "rabbit" && mob.variant == 99 && mob.custom_name().is_none() {
        let mut c = Compound::new();
        c.put("translate", Tag::String("entity.minecraft.killer_bunny".into()));
        mob.keep_mut().nbt.get_or_insert_with(Default::default).put("CustomName", Tag::Compound(c));
        mob.ext_mut().custom_name = Some("{translate:\"entity.minecraft.killer_bunny\"}".into());
    }
}

pub fn load_attributes(t: &Tag, out: &mut Vec<at::AttrOverride>) {
    let Tag::List(l) = t else { return };
    for a in l.iter().filter_map(Tag::as_compound) {
        let Some(id) = a.get("id").and_then(Tag::as_str).and_then(at::attr_id) else { continue };
        let o = at::get_mut(out, id);
        o.base = a.get("base").and_then(Tag::as_f64).or(o.base);
        if let Some(Tag::List(ms)) = a.get("modifiers") {
            o.modifiers = ms
                .iter()
                .filter_map(Tag::as_compound)
                .filter_map(|m| {
                    Some(at::Modifier {
                        id: m.get("id")?.as_str()?.to_string(),
                        amount: m.get("amount")?.as_f64()?,
                        op: at::Op::parse(m.get("operation")?.as_str()?)?,
                    })
                })
                .collect();
        }
    }
}

impl TenantRuntime {
    /// `EntityType.loadEntityRecursive`: a new entity of a kind, with its passengers.
    pub(crate) fn load_entity_quietly(&self, g: &mut TenantInner, kind: &str, uuid: Uuid, dim: Dimension, pos: [f64; 3], nbt: &Compound) -> Option<i32> {
        g.unseen = true;
        let id = self.load_entity(g, kind, uuid, dim, pos, nbt);
        g.unseen = false;
        id
    }

    pub(crate) fn load_entity(&self, g: &mut TenantInner, kind: &str, uuid: Uuid, dim: Dimension, pos: [f64; 3], nbt: &Compound) -> Option<i32> {
        let etype = atomic_data::entity_id_by_name(kind)?;
        let def = atomic_data::entity_def(etype)?;
        let eid = self.alloc_entity_id();
        let num = |k: &str, d: f64| nbt.get(k).and_then(Tag::as_f64).unwrap_or(d);
        let list = |k: &str| match nbt.get(k) {
            Some(Tag::List(l)) => l.iter().map(|v| v.as_f64().unwrap_or(0.0)).collect(),
            _ => Vec::new(),
        };
        let v = match list("Motion")[..] {
            [x, y, z] => [x, y, z].map(|v: f64| if v.abs() > 10.0 { 0.0 } else { v }),
            _ => [0.0; 3],
        };
        let (yaw, pitch) = match list("Rotation")[..] {
            [y, p] => (y as f32, p as f32),
            _ => (0.0, 0.0),
        };
        let mut extra = keep(kind, nbt);
        if let Some(x) = extra.as_mut().filter(|x| kind == "spawner_minecart" && x.get("SpawnPotentials").is_none()) {
            // BaseSpawner.load: only what it spawns next
            if let Some(d) = x.get("SpawnData").cloned() {
                let mut one = Compound::new();
                one.put("data", d);
                one.put("weight", Tag::Int(1));
                x.put("SpawnPotentials", Tag::List(vec![Tag::Compound(one)]));
            }
        }
        let tags = nbt.get("Tags").filter(|t| matches!(t, Tag::List(l) if !l.is_empty())).cloned();
        if is_mob(def) {
            let mut m = WorldMob::new(eid, uuid, etype, dim, pos[0], pos[1], pos[2]);
            load_mob(&mut m, nbt);
            self.add_mob(g, m);
        } else {
            let extra = match (extra, tags) {
                (x, None) => x,
                (x, Some(t)) => {
                    let mut x = x.unwrap_or_default();
                    x.put("Tags", t);
                    Some(x)
                }
            };
            let (on_ground, generic) = (flag(nbt, "OnGround"), extra.clone());
            if let Some(x) = extra {
                g.extras.insert(eid, x);
            }
            self.load_thing(g, kind, (eid, uuid, etype), dim, pos, v, (yaw, pitch), nbt, on_ground, generic, &num)?;
        }
        if let Some(t) = nbt.get("leash") {
            g.load_leash(eid, t);
        }
        if kind == "text_display" && nbt.get("text").is_some_and(super::resolve::depends) {
            // The entity is not at its place yet when it reads its text.
            let at = <[f64; 3]>::try_from(list("Pos")).unwrap_or_default();
            let now = g.entity_view(eid).and_then(|e| self.display_now(g, &e, at, nbt.get("text")));
            if let (Some(now), Some(e)) = (now, g.generic_entities.iter_mut().rfind(|e| e.entity_id == eid)) {
                e.nbt_mut().put("text", now.unwrap_or_else(|_| Tag::String(String::new())));
            }
        }
        if let Some(Tag::List(l)) = nbt.get("Passengers") {
            for p in l.iter().filter_map(Tag::as_compound) {
                let Some(k) = p.get("id").and_then(Tag::as_str) else { continue };
                let id = uuid_from(p.get("UUID")).unwrap_or_else(Uuid::new_v4);
                if let Some(r) = self.load_entity(g, k.trim_start_matches("minecraft:"), id, dim, pos, p) {
                    self.start_riding(g, r, eid, true);
                }
            }
        }
        let wait = num("PortalCooldown", 0.0) as i32;
        if wait > 0 {
            g.portals.crossings.entry(eid).or_default().cooldown = wait;
        }
        g.last_entity = eid;
        if !g.unseen {
            self.track_now(g, eid);
        }
        Some(eid)
    }

    #[allow(clippy::too_many_arguments)]
    fn load_thing(
        &self,
        g: &mut TenantInner,
        kind: &str,
        (entity_id, uuid, entity_type_id): (i32, Uuid, u16),
        dimension: Dimension,
        [x, y, z]: [f64; 3],
        [vx, vy, vz]: [f64; 3],
        (yaw, pitch): (f32, f32),
        nbt: &Compound,
        on_ground: bool,
        extra: Option<Box<Compound>>,
        num: &dyn Fn(&str, f64) -> f64,
    ) -> Option<()> {
        let stack = |k: &str| nbt.get(k).and_then(Tag::as_compound).and_then(item_from_nbt);
        match kind {
            "item" => {
                let item = stack("Item")?;
                g.dropped_items.push(DroppedItemEntity { no_gravity: flag(nbt, "NoGravity"), fall_distance: num("fall_distance", 0.0),
                    entity_id,
                    uuid,
                    dimension,
                    item,
                    x,
                    y,
                    z,
                    pickup_delay: num("PickupDelay", 0.0) as u16,
                    age_ticks: num("Age", 0.0) as i16,
                    health: num("Health", 5.0) as i16,
                    fire: num("Fire", 0.0) as i16,
                    vx,
                    vy,
                    vz,
                    on_ground,
                    tick_count: 0,
                    in_water: false,
                    water_h: 0.0,
                    lava_h: 0.0,
            step: None,
                });
            }
            "tnt" => g.primed_tnts.push(PrimedTntEntity { no_gravity: flag(nbt, "NoGravity"), fall_distance: num("fall_distance", 0.0), entity_id, uuid, dimension, x, y, z, fuse_ticks: num("fuse", 80.0) as u16, vx, vy, vz, on_ground }),
            "falling_block" => {
                let state = nbt.get("BlockState").and_then(Tag::as_compound).and_then(block_state_from_nbt).filter(|s| !atomic_world::blocks::is_air(*s));
                let state = state.or_else(|| atomic_data::default_state_by_name("sand"))?;
                let drop_item = num("DropItem", 1.0) != 0.0;
                let time = num("Time", 0.0) as u32;
                g.falling_blocks.push(FallingBlockEntity { no_gravity: flag(nbt, "NoGravity"), fall_distance: num("fall_distance", 0.0), entity_id, uuid, dimension, x, y, z, vx, vy, vz, state, time, on_ground: false, drop_item });
            }
            "experience_orb" => g.xp_orbs.push(ExperienceOrbEntity {
                no_gravity: flag(nbt, "NoGravity"), fall_distance: num("fall_distance", 0.0),
                entity_id,
                uuid,
                dimension,
                x,
                y,
                z,
                vx,
                vy,
                vz,
                value: num("Value", 0.0) as i32,
                count: (num("Count", 1.0) as i32).max(1),
                age: num("Age", 0.0) as i16,
                health: num("Health", 5.0) as i16,
                fire: num("Fire", 0.0) as i16,
                tick_count: 0,
                on_ground: false,
                following: None,
            }),
            _ if ProjectileKind::for_summon(kind).is_some() || kind == "spectral_arrow" => {
                let (mut k, damage) = ProjectileKind::for_summon(if kind == "spectral_arrow" { "arrow" } else { kind })?;
                match &mut k {
                    ProjectileKind::Arrow { pierce_left, .. } => *pierce_left = num("PierceLevel", 0.0) as u8,
                    ProjectileKind::Fireball { power } => *power = num("ExplosionPower", 1.0) as u8,
                    ProjectileKind::WitherSkull { blue } => *blue = flag(nbt, "dangerous"),
                    ProjectileKind::Trident { loyalty, item, .. } => {
                        if let Some(s) = stack("item") {
                            (*loyalty, *item) = (s.enchant_level_by_name("loyalty"), s);
                        }
                    }
                    _ => {}
                }
                // AbstractArrow.readAdditionalSaveData: a trident that does not say is a weak one, too.
                let damage = if k.is_arrow_like() { 2.0 } else { damage as f64 };
                let mut a = ArrowProjectile::new(dimension, k, [x, y, z], [vx, vy, vz], num("damage", damage) as f32);
                (a.entity_id, a.uuid) = (entity_id, uuid);
                a.no_gravity = flag(nbt, "NoGravity");
                a.in_ground = flag(nbt, "inGround");
                a.life = num("life", 0.0) as u16;
                a.shake = num("shake", 0.0) as u8;
                a.crit = flag(nbt, "crit");
                a.dealt = flag(nbt, "DealtDamage");
                a.pickup = num("pickup", 0.0) as u8;
                // One that is not shot by anybody keeps what every one of them starts with.
                a.power = num("acceleration_power", if a.kind.flies() { 0.1 } else { 0.0 });
                (a.yaw, a.pitch) = (yaw, pitch);
                let known = |g: &TenantInner, u: Uuid| {
                    let p = g.players.values().find(|p| p.uuid == u).map(|p| p.entity_id);
                    p.or_else(|| g.mobs.iter().find(|m| m.uuid == u).map(|m| m.entity_id))
                };
                a.owner = uuid_from(nbt.get("Owner"));
                a.shooter_id = a.owner.and_then(|u| known(g, u)).unwrap_or(-1);
                a.left_owner = flag(nbt, "LeftOwner");
                if let ProjectileKind::ShulkerBullet { target, dir, steps, d } = &mut a.kind {
                    (*dir, *steps) = (num("Dir", -1.0) as i8, num("Steps", 0.0) as i16);
                    *d = [num("TXD", 0.0), num("TYD", 0.0), num("TZD", 0.0)];
                    *target = uuid_from(nbt.get("Target")).and_then(|u| known(g, u)).unwrap_or(-1);
                }
                a.item = stack("Item").or_else(|| stack("item")).unwrap_or_else(|| {
                    let d = schema(kind).defaults.get("Item").or_else(|| schema(kind).defaults.get("item"));
                    d.and_then(Tag::as_compound).and_then(item_from_nbt).unwrap_or(ItemStack::EMPTY)
                });
                g.arrows.push(a);
            }
            _ if vehicle_kind(kind).is_some() => {
                let kind_ = vehicle_kind(kind)?;
                g.vehicles.push(VehicleEntity {
                    entity_id,
                    uuid,
                    entity_type_id,
                    kind: kind_,
                    dimension,
                    x,
                    y,
                    z,
                    yaw,
                    pitch,
                    vx,
                    vy,
                    vz,
                    passenger_eid: None,
                    enabled: num("Enabled", 1.0) != 0.0,
                    container: super::cmd_data::vehicle_items(kind, nbt),
                    phys: super::vehicle::VehiclePhys {
                        no_gravity: flag(nbt, "NoGravity"),
                        fuel: num("Fuel", 0.0) as i32,
                        push: [num("PushX", 0.0), num("PushZ", 0.0)],
                        flipped: flag(nbt, "FlippedRotation"),
                        fall: num("fall_distance", 0.0),
                        ..Default::default()
                    },
                });
                if let Some(x) = g.extras.get_mut(&entity_id) {
                    ["Fuel", "PushX", "PushZ"].iter().for_each(|k| {
                        x.remove(k);
                    });
                }
            }
            _ => {
                g.extras.remove(&entity_id);
                let (mut p, mut yaw, mut pitch) = ([x, y, z], yaw, pitch);
                if matches!(kind, "item_frame" | "glow_item_frame" | "painting" | "leash_knot") {
                    let block = match nbt.get("block_pos") {
                        Some(Tag::IntArray(b)) if b.len() == 3 => [b[0], b[1], b[2]],
                        _ => p.map(|v| v.floor() as i32),
                    };
                    let mut c = schema(kind).defaults.clone();
                    extra.iter().flat_map(|e| &e.0).for_each(|(k, v)| {
                        c.put(k.clone(), v.clone());
                    });
                    (p, yaw, pitch) = hang(kind, block, &c);
                }
                g.generic_entities.push(GenericEntity {
                    entity_id,
                    uuid,
                    entity_type_id,
                    dimension,
                    x: p[0],
                    y: p[1],
                    z: p[2],
                    yaw,
                    pitch,
                    vel: [vx, vy, vz],
                    age: 0,
                    state: [0; 5],
                    collided: false,
                    nbt: extra.map(|mut e| {
                        e.remove("block_pos");
                        if let Some(c) = e.remove("potion_contents") {
                            e.put("potion_contents", super::components::canonical("potion_contents", c));
                        }
                        e
                    }),
                });
                if kind.ends_with("item_frame") {
                    self.frame_signal(g, entity_id);
                }
            }
        }
        Some(())
    }

    /// Display name of an entity that was just made.
    pub(crate) fn name_of(&self, g: &TenantInner, eid: i32) -> Text {
        if eid == super::command_blocks::BLOCK {
            return super::command_blocks::speaker_name(g);
        }
        g.entity_view(eid).map_or(Text::lit(""), |v| v.display_name())
    }
}

pub fn vehicle_kind(name: &str) -> Option<VehicleKind> {
    Some(match name {
        "minecart" => VehicleKind::Minecart,
        "chest_minecart" => VehicleKind::ChestMinecart,
        "hopper_minecart" => VehicleKind::HopperMinecart,
        "furnace_minecart" => VehicleKind::FurnaceMinecart,
        "tnt_minecart" => VehicleKind::TntMinecart,
        "spawner_minecart" => VehicleKind::SpawnerMinecart,
        "command_block_minecart" => VehicleKind::CommandMinecart,
        n if n.ends_with("_boat") || n.ends_with("_raft") => VehicleKind::Boat,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tags_come_in_the_order_of_their_hashes() {
        let order = |l: &[&str]| hash_order(&l.iter().map(|s| s.to_string()).collect::<Vec<_>>()).into_iter().cloned().collect::<Vec<_>>();
        assert_eq!(order(&["s", "s1"]), ["s", "s1"]);
        assert_eq!(order(&["s", "s2"]), ["s2", "s"]);
        assert_eq!(order(&["s", "s0"]), ["s", "s0"]);
        assert_eq!(order(&(0..40).map(|_| "x").collect::<Vec<_>>()), ["x"]);
    }

    #[test]
    fn schemas_parse_and_keep_only_what_is_special() {
        for d in atomic_data::ENTITY_TYPES.iter() {
            assert!(schema(d.name).defaults.get("Motion").is_some());
        }
        let n = parse_snbt_compound("{HasStung:1,HasNectar:0b,Nonsense:3,Age:5,Silent:1b,hive_pos:[I;1,2,3]}").unwrap();
        let k = keep("bee", &n).unwrap();
        assert_eq!(super::super::nbt::to_snbt(&Tag::Compound(*k)), "{HasStung: 1b, hive_pos: [I; 1, 2, 3]}");
        assert!(keep("cow", &n).is_none());
    }
}

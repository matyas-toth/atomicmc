//! `NaturalSpawner`: mobs appearing around players, animals coming with new chunks, and
//! `finalizeSpawn` of what gets spawned.

use super::birth::{self, Reason};
use super::{index_of, Rng};
use crate::mob_ai::{MobExtra, WorldMob};
use crate::tenant::{TenantInner, TenantRuntime};
use crate::vanilla::gamerules::rule;
use atomic_data::{state_bits, MobCategory};
use atomic_plugin_api::SpawnCause;
use atomic_protocol::packets::*;
use atomic_protocol::types::BlockPos;
use atomic_world::source::Live;
use atomic_world::overlay::TenantWorld;
use atomic_world::physics::{block_collisions, Aabb};
use atomic_world::vredstone::{is_conductor, rel, tagged, Dir};
use atomic_world::worldgen::level::HeightmapKind;
use atomic_world::worldgen::random::{slime_chunk_random, RandomSource, WorldgenRandom};
use atomic_world::worldgen::structure::References;
use atomic_world::worldgen::{biome, data};
use atomic_world::{blocks, ChunkPos, Dimension, DimensionKind, World};
use rustc_hash::{FxHashMap, FxHashSet};
use std::borrow::Cow;
use std::sync::OnceLock;
use uuid::Uuid;

/// Chunks of a tenant that already got their structure mobs and animals, one bit each.
#[derive(Debug, Default)]
pub struct Populated {
    regions: FxHashMap<(Dimension, i32, i32), Box<[u32; 32]>>,
    /// Whether mobs come with chunks, or only things.
    enabled: bool,
}

impl Populated {
    pub fn load(enabled: bool, saved: &[(u8, i32, i32, Vec<u32>)]) -> Self {
        let mut p = Populated { regions: FxHashMap::default(), enabled };
        p.add(World::FIRST, saved);
        p
    }

    pub fn add(&mut self, world: World, saved: &[(u8, i32, i32, Vec<u32>)]) {
        let one = |(d, x, z, b): &(u8, i32, i32, Vec<u32>)| {
            Some(((world.dimension(DimensionKind::from_u8(*d)), *x, *z), Box::new(b.as_slice().try_into().ok()?)))
        };
        self.regions.extend(saved.iter().filter_map(one));
    }

    pub fn save(&self, world: World) -> Vec<(u8, i32, i32, Vec<u32>)> {
        self.regions.iter().filter(|(k, _)| k.0.world == world).map(|(k, b)| (k.0.kind as u8, k.1, k.2, b.to_vec())).collect()
    }

    pub fn forget(&mut self, world: World) {
        self.regions.retain(|k, _| k.0.world != world);
    }

    pub fn has(&self, dim: Dimension, c: ChunkPos) -> bool {
        self.regions.get(&(dim, c.x >> 5, c.z >> 5)).is_some_and(|b| b[(c.z & 31) as usize] >> (c.x & 31) & 1 != 0)
    }

    /// False when the chunk was there before.
    fn insert(&mut self, dim: Dimension, c: ChunkPos) -> bool {
        if self.has(dim, c) {
            return false;
        }
        self.regions.entry((dim, c.x >> 5, c.z >> 5)).or_default()[(c.z & 31) as usize] |= 1 << (c.x & 31);
        true
    }

    fn remove(&mut self, dim: Dimension, c: ChunkPos) {
        if let Some(b) = self.regions.get_mut(&(dim, c.x >> 5, c.z >> 5)) {
            b[(c.z & 31) as usize] &= !(1 << (c.x & 31));
        }
    }
}

/// `MobSpawnSettings.SpawnerData`
#[derive(Debug, Clone, Copy)]
struct Entry {
    kind: u16,
    weight: i32,
    min: i32,
    max: i32,
}

const CATEGORIES: [(&str, MobCategory, i32, u64); 7] = [
    ("monster", MobCategory::Monster, 70, 1),
    ("creature", MobCategory::Creature, 10, 400),
    ("ambient", MobCategory::Ambient, 15, 1),
    ("axolotls", MobCategory::Axolotls, 5, 1),
    ("underground_water_creature", MobCategory::UndergroundWater, 5, 1),
    ("water_creature", MobCategory::WaterCreature, 5, 1),
    ("water_ambient", MobCategory::WaterAmbient, 20, 1),
];

/// Places a group tries at most: 4, or as many as the largest group has.
const MOST_STEPS: i32 = 8;

fn entries(v: &'static serde_json::Value) -> Vec<Entry> {
    let int = |v: &serde_json::Value, d: i32| v.as_i64().map_or(d, |v| v as i32);
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|e| {
            let name = data::strip(e["type"].as_str()?);
            Some(Entry {
                kind: atomic_data::entity_id_by_name(name)?,
                weight: int(&e["weight"], 1),
                min: int(&e["minCount"], 1),
                max: int(&e["maxCount"], 1),
            })
        })
        .collect()
}

fn biome_mobs(biome: u8, category: usize) -> &'static [Entry] {
    static T: OnceLock<Vec<[Vec<Entry>; 7]>> = OnceLock::new();
    let t = T.get_or_init(|| {
        (0..biome::BIOME_COUNT as u8)
            .map(|b| {
                let v = data::require(&format!("worldgen/biome/{}", biome::biome_name(b)));
                std::array::from_fn(|i| entries(&v["spawners"][CATEGORIES[i].0]))
            })
            .collect()
    });
    &t[biome as usize][category]
}

fn pick(list: &[Entry], mut roll: impl FnMut(i32) -> i32) -> Option<Entry> {
    let total: i32 = list.iter().map(|e| e.weight).sum();
    if total <= 0 {
        return None;
    }
    let mut r = roll(total);
    list.iter()
        .find(|e| {
            r -= e.weight;
            r < 0
        })
        .copied()
}

fn category_of(kind: u16) -> Option<usize> {
    let c = atomic_data::entity_def(kind)?.category;
    CATEGORIES.iter().position(|x| x.1 as u8 == c as u8)
}

fn name(kind: u16) -> &'static str {
    atomic_data::entity_def(kind).map_or("", |d| d.name)
}

fn is(w: &TenantWorld, p: BlockPos, n: &str) -> bool {
    atomic_data::block_def_for_state(w.get_block(p)).name == n
}

/// `Block.isValidSpawn` of the block below.
pub(super) fn valid_floor(st: u16, kind: u16) -> bool {
    let n = atomic_data::block_def_for_state(st).name;
    let fire_immune = atomic_data::entity_def(kind).is_some_and(|d| d.flags & atomic_data::entity_flags::FIRE_IMMUNE != 0);
    match n {
        "magma_block" => fire_immune,
        "bedrock" | "barrier" | "end_portal" | "nether_portal" | "sculk_shrieker" => false,
        "soul_sand" | "mud" | "tinted_glass" if n != "tinted_glass" => true,
        "ice" | "frosted_ice" => name(kind) == "polar_bear",
        _ if tagged(st, "leaves") => matches!(name(kind), "ocelot" | "parrot"),
        _ if n.ends_with("glass") || n.ends_with("copper_grate") || n.ends_with("_trapdoor") => false,
        _ => {
            // isFaceSturdy(UP) and light emission below 14
            atomic_world::vredstone::face_sturdy(st, Dir::Up) && atomic_data::state_luminance(st) < 14
        }
    }
}

/// `NaturalSpawner.isValidEmptySpawnBlock`
pub(super) fn empty_enough(st: u16, kind: u16) -> bool {
    let full = atomic_data::collision_boxes(st) == [[0.0, 0.0, 0.0, 1.0, 1.0, 1.0]];
    let n = atomic_data::block_def_for_state(st).name;
    !full
        && state_bits::fluid_kind(st) == 0
        && !tagged(st, "prevent_mob_spawning_inside")
        && !matches!(n, "redstone_wire" | "redstone_torch" | "redstone_wall_torch" | "lever" | "daylight_detector")
        && !n.ends_with("_button")
        && !n.ends_with("_pressure_plate")
        && !matches!(super::path::state_type(st), super::path::PathType::DamageFire | super::path::PathType::DamageOther | super::path::PathType::PowderSnow)
        && !(n == "wither_rose" && !matches!(name(kind), "wither" | "wither_skeleton"))
}

/// `SpawnPlacements.isSpawnPositionOk`
pub(super) fn placement_ok(w: &TenantWorld, kind: u16, p: BlockPos) -> bool {
    let st = w.get_block(p);
    let at = |d: Dir| w.get_block(rel(p, d));
    match name(kind) {
        "axolotl" | "cod" | "dolphin" | "drowned" | "guardian" | "elder_guardian" | "pufferfish" | "salmon" | "squid" | "tropical_fish"
        | "glow_squid" => state_bits::fluid_kind(st) == 1 && !is_conductor(at(Dir::Up)),
        "strider" => state_bits::fluid_kind(st) == 2,
        "evoker" | "fox" | "illusioner" | "panda" | "phantom" | "shulker" | "trader_llama" | "vex" | "vindicator" | "warden" => true,
        _ => empty_enough(st, kind) && valid_floor(at(Dir::Down), kind) && empty_enough(at(Dir::Up), kind),
    }
}

pub(super) struct Light {
    dark: i32,
    thunder: bool,
    difficulty: u8,
    /// A mob spawner asks (`EntitySpawnReason.isSpawner`).
    spawner: bool,
}

fn raw(w: &TenantWorld, p: BlockPos, dark: i32) -> i32 {
    let (s, b) = w.light_at(p);
    (s as i32 - dark).max(b as i32).max(0)
}

/// `Monster.isDarkEnoughToSpawn`
fn dark_enough(w: &TenantWorld, p: BlockPos, l: &Light, r: &mut Rng) -> bool {
    let (sky, block) = w.light_at(p);
    if sky as i32 > r.int(32) {
        return false;
    }
    let limit = if w.dimension.is_nether() { 15 } else { 0 };
    if limit < 15 && block as i32 > limit {
        return false;
    }
    let b = if l.thunder { (sky as i32 - 10).max(block as i32) } else { (sky as i32 - l.dark).max(block as i32) };
    b <= match w.dimension.kind {
        DimensionKind::TheNether => 7,
        DimensionKind::TheEnd => 15,
        DimensionKind::Overworld => r.int(8),
    }
}

/// `SpawnPlacements.checkSpawnRules`; `natural` is false for animals coming with a chunk.
pub(super) fn rules(w: &TenantWorld, kind: u16, p: BlockPos, l: &Light, natural: bool, r: &mut Rng) -> bool {
    let below = rel(p, Dir::Down);
    let on = |tag: &str| tagged(w.get_block(below), tag);
    let bright = |w: &TenantWorld| !natural || raw(w, p, 0) > 8;
    let water = |q: BlockPos| state_bits::fluid_kind(w.get_block(q)) == 1;
    let peaceful = l.difficulty == 0;
    let floor = || l.spawner || valid_floor(w.get_block(below), kind);
    let sky = |q: BlockPos| l.spawner || w.light_at(q).0 >= 15;
    let monster = |r: &mut Rng| !peaceful && dark_enough(w, p, l, r) && floor();
    match name(kind) {
        "cod" | "salmon" | "pufferfish" | "tropical_fish" | "squid" | "dolphin" => {
            let lush = name(kind) == "tropical_fish" && biome::biome_name(w.biome(p)) == "lush_caves";
            water(below) && water(rel(p, Dir::Up)) && (lush || (50..=63).contains(&p.y))
        }
        "axolotl" => on("axolotls_spawnable_on"),
        "glow_squid" => p.y <= 30 && raw(w, p, 0) == 0 && is(w, p, "water"),
        "guardian" => (r.int(20) == 0 || l.spawner || !sky(p)) && !peaceful && (l.spawner || water(p)) && water(below),
        "drowned" => {
            if l.spawner {
                return !peaceful && dark_enough(w, p, l, r);
            }
            if !water(below) || peaceful || !dark_enough(w, p, l, r) || !water(p) {
                return false;
            }
            let b = biome::biome_name(w.biome(p));
            if b == "river" || b == "frozen_river" { r.int(15) == 0 } else { r.int(40) == 0 && p.y < 63 - 5 }
        }
        "husk" => monster(r) && sky(p),
        "stray" => {
            let mut q = rel(p, Dir::Up);
            while is(w, q, "powder_snow") {
                q = rel(q, Dir::Up);
            }
            monster(r) && sky(rel(q, Dir::Down))
        }
        "bat" => {
            let top = w.height(HeightmapKind::WorldSurface, p.x, p.z);
            p.y < top && !r.bool() && raw(w, p, l.dark) <= r.int(4) && on("bats_spawnable_on") && floor()
        }
        "ghast" => !peaceful && r.int(20) == 0 && floor(),
        "magma_cube" => !peaceful,
        "zombified_piglin" => !peaceful && !is(w, below, "nether_wart_block"),
        "hoglin" | "piglin" => !is(w, below, "nether_wart_block"),
        "blaze" | "zoglin" | "breeze" | "silverfish" | "endermite" => !peaceful && floor(),
        "strider" => {
            let mut q = rel(p, Dir::Up);
            while state_bits::fluid_kind(w.get_block(q)) == 2 {
                q = rel(q, Dir::Up);
            }
            blocks::is_air(w.get_block(q))
        }
        "slime" => {
            if peaceful || l.spawner {
                return !peaceful;
            }
            let b = biome::biome_name(w.biome(p));
            if matches!(b, "swamp" | "mangrove_swamp") && p.y > 50 && p.y < 70 {
                let moon = [1.0, 0.75, 0.5, 0.25, 0.0, 0.25, 0.5, 0.75][w_moon(l)];
                if r.f32() < 0.5 && r.f32() < moon && raw(w, p, l.dark) <= r.int(8) {
                    return floor();
                }
            }
            r.int(10) == 0
                && p.y < 40
                && slime_chunk_random(p.x >> 4, p.z >> 4, w.seed as i64, 987_234_911).next_int(10) == 0
                && floor()
        }
        "turtle" => p.y < 63 + 4 && is(w, below, "sand") && bright(w),
        "frog" => on("frogs_spawnable_on") && bright(w),
        "goat" => on("goats_spawnable_on") && bright(w),
        "mooshroom" => on("mooshrooms_spawnable_on") && bright(w),
        "rabbit" => on("rabbits_spawnable_on") && bright(w),
        "wolf" => on("wolves_spawnable_on") && bright(w),
        "fox" => on("foxes_spawnable_on") && bright(w),
        "parrot" => on("parrots_spawnable_on") && bright(w),
        "camel" => on("camels_spawnable_on") && bright(w),
        "armadillo" => on("armadillo_spawnable_on") && bright(w),
        "polar_bear" => {
            let b = biome::biome_name(w.biome(p));
            if matches!(b, "frozen_ocean" | "deep_frozen_ocean") { bright(w) && on("polar_bears_spawnable_on_alternate") } else { on("animals_spawnable_on") && bright(w) }
        }
        "ocelot" => r.int(3) != 0,
        _ => match atomic_data::entity_def(kind).map(|d| d.category) {
            Some(MobCategory::Creature) => on("animals_spawnable_on") && bright(w),
            Some(MobCategory::Monster) => monster(r),
            _ => floor(),
        },
    }
}

/// Phase of the moon travels in the upper bits of the darkness.
fn w_moon(l: &Light) -> usize {
    (l.dark >> 8) as usize & 7
}

fn spawn_box(kind: u16, p: [f64; 3]) -> Aabb {
    let d = atomic_data::entity_def(kind).map_or((0.6, 1.8), |d| (d.width as f64, d.height as f64));
    // Slimes and magma cubes check the box of the largest size.
    let s = if matches!(name(kind), "slime" | "magma_cube") { 4.0 } else { 1.0 };
    let (w, h) = if s > 1.0 { (0.52 * s, 0.52 * s) } else { d };
    Aabb::of_entity(p[0], p[1], p[2], w, h)
}

/// How many mobs of a category every player still has room for. Asked for every chunk around every
/// player, so in a form that several players are compared at once.
struct Rooms {
    /// Smallest and largest block coordinate within 136 blocks of each player.
    x: [Vec<i32>; 2],
    z: [Vec<i32>; 2],
    left: Vec<i32>,
}

impl Rooms {
    fn new(players: &[(f64, f64, f64)], left: impl Iterator<Item = i32>) -> Self {
        let within = |at: fn(&(f64, f64, f64)) -> f64| {
            [players.iter().map(|p| (at(p) - 136.0).ceil() as i32).collect(), players.iter().map(|p| (at(p) + 136.0).floor() as i32).collect()]
        };
        Rooms { x: within(|p| p.0), z: within(|p| p.2), left: left.collect() }
    }

    /// Of the player near the middle of a chunk with the least room; `i32::MAX` without any.
    fn at(&self, c: ChunkPos) -> i32 {
        let (x, z) = (c.x * 16 + 8, c.z * 16 + 8);
        let mut least = i32::MAX;
        let (x0, x1, z0, z1) = (&self.x[0], &self.x[1], &self.z[0], &self.z[1]);
        for ((((x0, x1), z0), z1), left) in x0.iter().zip(x1).zip(z0).zip(z1).zip(&self.left) {
            let near = (*x0 <= x) & (x <= *x1) & (*z0 <= z) & (z <= *z1);
            least = least.min(if near { *left } else { i32::MAX });
        }
        least
    }

    /// `n` mobs came to a chunk.
    fn take(&mut self, c: ChunkPos, n: i32) {
        let (x, z) = (c.x * 16 + 8, c.z * 16 + 8);
        for (i, left) in self.left.iter_mut().enumerate() {
            if (self.x[0][i]..=self.x[1][i]).contains(&x) && (self.z[0][i]..=self.z[1][i]).contains(&z) {
                *left -= n;
            }
        }
    }
}

impl TenantRuntime {
    /// One mob from the natural spawner, spawners, eggs and splitting.
    pub(crate) fn spawn_mob_at(&self, g: &mut TenantInner, kind: &str, dim: Dimension, p: [f64; 3], yaw: f32) -> Option<i32> {
        let kind = atomic_data::entity_id_by_name(kind)?;
        let mut m = WorldMob::new(self.alloc_entity_id(), Uuid::new_v4(), kind, dim, p[0], p[1], p[2]);
        m.yaw = yaw;
        Some(self.add_mob(g, m))
    }

    pub(crate) fn add_mob(&self, g: &mut TenantInner, mut m: WorldMob) -> i32 {
        self.parts_too(&mut m);
        let id = m.entity_id;
        // Its owner may well be here.
        if let (MobExtra::Tamed { owner_eid }, Some(who)) = (&mut m.extra, m.owner_uuid) {
            if let Some(p) = g.players.values().find(|p| p.uuid == who) {
                *owner_eid = p.entity_id;
            }
        }
        g.mobs.push(m);
        id
    }

    /// `SpawnUtil.trySpawnMob` of the golem a village calls for.
    pub(crate) fn summon_golem(&self, g: &mut TenantInner, dim: Dimension, at: BlockPos, r: &mut Rng) -> bool {
        const NOT_ON: [&str; 13] = [
            "cobweb", "cactus", "glass_pane", "conduit", "ice", "tnt", "glowstone", "beacon", "sea_lantern", "frosted_ice", "tinted_glass", "glass", "",
        ];
        let Some(kind) = atomic_data::entity_id_by_name("iron_golem") else { return false };
        for _ in 0..10 {
            let (x, z) = (at.x + r.int(17) - 8, at.z + r.int(17) - 8);
            let w = g.world_for_mut(dim);
            let mut above = w.get_block(BlockPos::new(x, at.y + 6, z));
            let floor = (at.y - 7..at.y + 6).rev().find(|y| {
                let st = w.get_block(BlockPos::new(x, *y, z));
                let n = atomic_data::block_def_for_state(st).name;
                let free = atomic_world::blocks::is_air(above) || state_bits::fluid_kind(above) != 0 && !state_bits::blocks_motion(above);
                above = st;
                free && (state_bits::legacy_solid(st) || n == "powder_snow")
                    && !NOT_ON.contains(&n)
                    && !n.ends_with("_stained_glass_pane")
                    && !n.ends_with("_stained_glass")
                    && !n.ends_with("_leaves")
            });
            let Some(y) = floor.map(|y| y + 1) else { continue };
            // IronGolem.checkSpawnObstruction
            let st = |dy: i32| w.get_block(BlockPos::new(x, y + dy, z));
            if !(0..3).all(|dy| empty_enough(st(dy), kind)) || !atomic_data::state_props::face_sturdy(st(-1), 1) {
                continue;
            }
            let mut m = WorldMob::new(self.alloc_entity_id(), Uuid::new_v4(), kind, dim, x as f64 + 0.5, y as f64, z as f64 + 0.5);
            m.yaw = r.f32() * 360.0;
            if unobstructed(g, &m) {
                self.add_mob(g, m);
                g.survival_dirty = true;
                return true;
            }
        }
        false
    }

    pub(crate) fn sync_sheep(&self, g: &mut TenantInner, i: usize) {
        let m = &g.mobs[i];
        let MobExtra::Sheep { sheared } = m.extra else { return };
        let p = encode_entity_byte_metadata(m.entity_id, 17, m.color | (sheared as u8) << 4, self.compression());
        g.to_watchers(m.entity_id, p);
    }

    /// `Animal.spawnChildFromBreeding`
    pub(crate) fn spawn_child_from_breeding(&self, g: &mut TenantInner, a: i32, b: i32) {
        let (Some(i), Some(j)) = (index_of(g, a), index_of(g, b)) else { return };
        let m = &g.mobs[i];
        if m.def().name == "turtle" {
            // TurtleBreedGoal.breed: an egg to lay at home
            if let Some(super::special::Special::Turtle { eggs, .. }) = g.mobs[i].ai.as_mut().map(|a| &mut a.special) {
                *eggs = true;
            }
            return self.bred(g, a, b, None);
        }
        let kind = super::heirs::kind_of(m.def().name, g.mobs[j].def().name);
        let etype = atomic_data::entity_id_by_name(kind).unwrap_or(m.entity_type_id);
        let mut baby = WorldMob::new(self.alloc_entity_id(), Uuid::new_v4(), etype, m.dimension, m.x, m.y, m.z);
        baby.age = -24000;
        baby.is_baby = true;
        if let (MobExtra::Tamed { owner_eid }, "wolf" | "cat") = (&m.extra, kind) {
            let owner_eid = *owner_eid;
            baby.extra = MobExtra::Tamed { owner_eid };
            baby.owner_uuid = m.owner_uuid;
        }
        super::beasts::damage_of_age(&mut baby);
        let at = BlockPos::new(m.x.floor() as i32, m.y.floor() as i32, m.z.floor() as i32);
        let wild = g.world_for(m.dimension).map_or(0, |w| super::birth::rabbit_of(w.biome(at), &mut Rng(baby.uuid.as_u128() as u64)));
        super::heirs::takes_after(&mut baby, &g.mobs[i], &g.mobs[j], wild);
        if kind == "fox" {
            // Whoever brought them together
            for k in [i, j] {
                if let Some(who) = g.mobs[k].keep.as_ref().and_then(|x| x.love_cause) {
                    super::foxes::befriend(&mut baby, who);
                }
            }
        }
        self.bred(g, a, b, Some(baby));
    }

    /// `Animal.finalizeSpawnChildFromBreeding`
    pub(crate) fn bred(&self, g: &mut TenantInner, a: i32, b: i32, baby: Option<WorldMob>) {
        let (Some(i), Some(j)) = (index_of(g, a), index_of(g, b)) else { return };
        let m = &g.mobs[i];
        let (dim, p) = (m.dimension, [m.x, m.y, m.z]);
        // The one who fed either of them had a hand in it.
        let feeder = [i, j].iter().find_map(|k| g.mobs[*k].keep.as_ref()?.love_cause);
        for k in [i, j] {
            g.mobs[k].age = 6000;
            g.mobs[k].love_ticks = 0;
        }
        let child = baby.as_ref().map(crate::vanilla::advancements::mob_subject);
        if let Some(baby) = baby {
            self.add_mob(g, baby);
        }
        let feeder = feeder.and_then(|u| g.players.values().find(|p| p.uuid == u)).map(|p| p.entity_id);
        if let Some(p) = feeder {
            self.award_custom(g, p, "animals_bred", 1);
        }
        if let (Some(p), Some(x), Some(y)) = (feeder, g.subject(a), g.subject(b)) {
            use crate::vanilla::advancements::about;
            self.criterion(g, p, "bred_animals", &|g, w, me| {
                let is = |k: &str, s| about(g, &w[k], s, me.pos);
                child.as_ref().map_or(w["child"].is_null(), |c| is("child", c))
                    && (is("parent", &x) && is("partner", &y) || is("parent", &y) && is("partner", &x))
            });
        }
        g.to_watchers(a, encode_entity_event(a, 18, self.compression()));
        if g.rules(dim).get_bool(rule::DO_MOB_LOOT) {
            let xp = g.world_for_mut(dim).rand_int(7) as i32 + 1;
            self.award_xp_locked(g, dim, (p[0], p[1], p[2]), xp);
        }
        g.survival_dirty = true;
    }

    pub(super) fn light(&self, g: &TenantInner, dim: Dimension) -> Light {
        let dark = crate::tenant::sky_darken_and_angle(g, dim).0;
        let moon = (g.day_time(dim) / 24_000).rem_euclid(8) as i32;
        Light { dark: dark | moon << 8, thunder: g.thundering(dim), difficulty: g.difficulty(dim), spawner: false }
    }

    /// Whether a mob spawner may put a mob at `at`: room, light and what its data asks for.
    pub(crate) fn spawner_position(&self, g: &TenantInner, dim: Dimension, kind: &str, at: [f64; 3], custom: Option<&crate::vanilla::nbt::Compound>) -> bool {
        let (Some(id), Some(w)) = (atomic_data::entity_id_by_name(kind), g.world_for(dim)) else { return false };
        if !block_collisions(w, &spawn_box(id, at)).is_empty() {
            return false;
        }
        let p = BlockPos::new(at[0].floor() as i32, at[1].floor() as i32, at[2].floor() as i32);
        let mut light = self.light(g, dim);
        light.spawner = true;
        if !dim.is_overworld() {
            light.dark &= !0xFF;
        }
        let mut r = Rng(g.meta.world_age as u64 ^ self.tenant_hash ^ (at[0].to_bits() ^ at[2].to_bits()));
        if let Some(c) = custom {
            let friendly = !matches!(atomic_data::entity_def(id).map(|d| d.category), Some(MobCategory::Monster));
            if !friendly && light.difficulty == 0 {
                return false;
            }
            let (sky, block) = w.light_at(p);
            let within = |k: &str, v: u8| {
                use crate::vanilla::nbt::Tag;
                let n = |t: Option<&Tag>, d: f64| t.and_then(Tag::as_f64).unwrap_or(d);
                let (lo, hi) = match c.get(k) {
                    Some(Tag::Compound(r)) => (n(r.get("min_inclusive"), 0.0), n(r.get("max_inclusive"), 15.0)),
                    Some(Tag::List(l)) if l.len() == 2 => (n(l.first(), 0.0), n(l.get(1), 15.0)),
                    Some(Tag::IntArray(l)) if l.len() == 2 => (l[0] as f64, l[1] as f64),
                    t => (n(t, 0.0), n(t, 15.0)),
                };
                (lo..=hi).contains(&(v as f64))
            };
            if !within("block_light_limit", block) || !within("sky_light_limit", sky) {
                return false;
            }
        } else if !rules(w, id, p, &light, true, &mut r) {
            return false;
        }
        let m = WorldMob::new(0, Uuid::nil(), id, dim, at[0], at[1], at[2]);
        free_of_liquid(w, &m) && (custom.is_some() || likes(w, &m, &light)) && unobstructed(g, &m)
    }

    /// `ServerChunkCache.tickChunks`: natural spawning around every player.
    pub(crate) fn tick_spawning(&self, g: &mut TenantInner, now: u64) {
        let mut r = Rng(now.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ self.tenant_hash);
        for dim in g.dimensions() {
            let players: Vec<(f64, f64, f64)> =
                g.players.values().filter(|p| p.dimension == dim && p.gamemode != 3).map(|p| (p.x, p.y, p.z)).collect();
            if players.is_empty() || !g.rules(dim).get_bool(rule::DO_MOB_SPAWNING) {
                continue;
            }
            let mut light = self.light(g, dim);
            let moon = light.dark >> 8;
            light.dark = if dim.is_overworld() { light.dark & 0xFF } else { 0 } | moon << 8;
            // Per-player mob caps: what counts against a player is within their simulation distance.
            let near = |m: &WorldMob, p: &(f64, f64, f64)| (m.x - p.0).abs() <= 136.0 && (m.z - p.2).abs() <= 136.0;
            let mut count = vec![[0i32; 7]; players.len()];
            for m in g.mobs.iter().filter(|m| m.dimension == dim && !m.ext.as_ref().is_some_and(|e| e.persistence_required)) {
                if let Some(c) = category_of(m.entity_type_id) {
                    for (i, p) in players.iter().enumerate() {
                        count[i][c] += near(m, p) as i32;
                    }
                }
            }
            let range = g.view_distance(dim).clamp(2, 8);
            let mut chunks: Vec<ChunkPos> = Vec::new();
            let mut known = FxHashSet::default();
            for p in &players {
                let c = ChunkPos::from_block(p.0.floor() as i32, p.2.floor() as i32);
                for x in -range..=range {
                    for z in -range..=range {
                        let q = ChunkPos::new(c.x + x, c.z + z);
                        let (dx, dz) = ((q.x * 16 + 8) as f64 - p.0, (q.z * 16 + 8) as f64 - p.2);
                        // playerIsCloseEnoughForSpawning: 128 blocks from the chunk centre
                        if dx * dx + dz * dz < 16384.0 && (players.len() == 1 || known.insert(q)) {
                            chunks.push(q);
                        }
                    }
                }
            }
            if now % 20 == 0 {
                chunks.iter().for_each(|c| *g.inhabited.entry((dim, *c)).or_default() += 20);
            }
            let mut spawning = Vec::new();
            for (ci, cat) in CATEGORIES.iter().enumerate() {
                let hostile = ci == 0;
                let allowed = if hostile { g.monsters_spawn(dim) && light.difficulty > 0 } else { g.animals_spawn(dim) };
                if !allowed || now % cat.3 != 0 {
                    continue;
                }
                spawning.push((ci, Rooms::new(&players, count.iter().map(|c| cat.2 - c[ci]))));
            }
            if spawning.is_empty() {
                continue;
            }
            // One chunk after the other, like vanilla: what one category reads is still in the CPU's cache for the next.
            let start = r.int(chunks.len() as i32) as usize;
            for k in 0..chunks.len() {
                let c = chunks[(start + k) % chunks.len()];
                let mut possible = None;
                for (ci, rooms) in &mut spawning {
                    let room = rooms.at(c);
                    if room <= 0 || room == i32::MAX {
                        continue;
                    }
                    let possible = *possible.get_or_insert_with(|| categories_at(g, dim, c, &players));
                    if possible >> *ci & 1 == 0 {
                        continue;
                    }
                    let made = self.spawn_in_chunk(g, dim, c, *ci, room, &players, &light, &mut r);
                    if made > 0 {
                        rooms.take(c, made);
                    }
                }
            }
        }
    }

    /// `NaturalSpawner.spawnCategoryForChunk`
    #[allow(clippy::too_many_arguments)]
    fn spawn_in_chunk(
        &self,
        g: &mut TenantInner,
        dim: Dimension,
        c: ChunkPos,
        cat: usize,
        room: i32,
        players: &[(f64, f64, f64)],
        light: &Light,
        r: &mut Rng,
    ) -> i32 {
        let Some(w) = g.world_for(dim) else { return 0 };
        // getRandomPosWithin
        let (x, z) = (c.x * 16 + r.int(16), c.z * 16 + r.int(16));
        let top = w.height(HeightmapKind::WorldSurface, x, z) + 1;
        let y = dim.min_y() + r.int(top - dim.min_y() + 1);
        // Nothing spawns further away than this from every player, wherever the group wanders to.
        let within = |p: &(f64, f64, f64)| {
            let level = 128.0 * 128.0 - (p.1 - y as f64).powi(2);
            let wander = (MOST_STEPS * 5 + 1) as f64 * std::f64::consts::SQRT_2;
            level >= 0.0 && (p.0 - x as f64).powi(2) + (p.2 - z as f64).powi(2) <= (level.sqrt() + wander).powi(2)
        };
        if y < dim.min_y() + 1 || !players.iter().any(within) || is_conductor(w.get_block(BlockPos::new(x, y, z))) {
            return 0;
        }
        let spawn = g.spawn_point(dim);
        let mut made = 0;
        for _ in 0..3 {
            let (mut px, mut pz) = (x, z);
            let mut entry: Option<Entry> = None;
            let mut n = (r.f32() * 4.0).ceil() as i32;
            let mut group = 0;
            let mut born = birth::Group::default();
            let mut i = 0;
            while i < n {
                i += 1;
                px += r.int(6) - r.int(6);
                pz += r.int(6) - r.int(6);
                let p = BlockPos::new(px, y, pz);
                let at = [px as f64 + 0.5, y as f64, pz as f64 + 0.5];
                let d2 = players
                    .iter()
                    .map(|p| (p.0 - at[0]).powi(2) + (p.1 - at[1]).powi(2) + (p.2 - at[2]).powi(2))
                    .fold(f64::INFINITY, f64::min);
                let near_spawn = dim.is_overworld() && {
                    let s = [spawn.x as f64 + 0.5, spawn.y as f64 + 0.5, spawn.z as f64 + 0.5];
                    (s[0] - at[0]).powi(2) + (s[1] - at[1]).powi(2) + (s[2] - at[2]).powi(2) < 576.0
                };
                if d2 <= 576.0 || near_spawn {
                    continue;
                }
                let far = d2 > 128.0 * 128.0;
                if far && entry.is_some() {
                    continue;
                }
                let Some(w) = g.world_for(dim) else { continue };
                let Some(structures) = w.spawn_structures(ChunkPos::from_block(px, pz)) else { continue };
                // The first of a group says what the others are, and those have to be at home where they are.
                let (e, at_home) = match entry {
                    Some(e) => (e, None),
                    None => {
                        let list = mobs_at(w, cat, p, r, &structures);
                        let Some(e) = list.as_deref().and_then(|l| pick(l, |n| r.int(n))) else { break };
                        n = e.min + r.int(1 + e.max - e.min);
                        entry = Some(e);
                        (e, Some(true))
                    }
                };
                if far
                    || !placement_ok(w, e.kind, p)
                    || !at_home.unwrap_or_else(|| mobs_at(w, cat, p, r, &structures).is_some_and(|l| l.iter().any(|x| x.kind == e.kind)))
                    || !rules(w, e.kind, p, light, true, r)
                    || !block_collisions(w, &spawn_box(e.kind, at)).is_empty()
                {
                    continue;
                }
                let mut m = WorldMob::new(self.alloc_entity_id(), Uuid::new_v4(), e.kind, dim, at[0], at[1], at[2]);
                m.yaw = r.f32() * 360.0;
                if !free_of_liquid(w, &m) || !likes(w, &m, light) || !unobstructed(g, &m) {
                    continue;
                }
                if !self.may_spawn(g, name(e.kind), dim, at, SpawnCause::Natural) {
                    continue;
                }
                let b = g.birth_at(dim, at, Reason::Natural);
                let jockey = birth::be_born(&mut m, &b, &mut born, r);
                let kind = name(e.kind);
                let id = m.entity_id;
                self.add_mob(g, m);
                if let Some(j) = jockey {
                    self.bring(g, id, j, &b);
                }
                made += 1;
                group += 1;
                let max = match kind {
                    "ghast" | "pillager" | "happy_ghast" => 1,
                    "horse" | "donkey" | "mule" | "llama" => 6,
                    "wolf" | "cod" | "salmon" | "pufferfish" | "tropical_fish" => 8,
                    _ => 4,
                };
                if made >= max || made >= room {
                    return made;
                }
                let _ = group;
            }
        }
        made
    }

    /// Entities that come with chunks a tenant sees for the first time: structure mobs and the
    /// animals of `NaturalSpawner.spawnMobsForChunkGeneration`.
    pub(crate) fn populate_chunk(&self, g: &mut TenantInner, dim: Dimension, c: ChunkPos) {
        if !g.populated.insert(dim, c) {
            return;
        }
        let missing = Live::misses();
        let light = self.light(g, dim);
        let mobs = g.populated.enabled && g.features().mob_ai;
        let animals = mobs && g.animals_spawn(dim) && g.rules(dim).get_bool(rule::DO_MOB_SPAWNING);
        let Some(w) = g.world_for(dim) else { return };
        let base = w.base(c);
        let mut out = Vec::new();
        // What comes from a file brings its own.
        let from_map = w.source.in_map(c);
        if animals && !from_map && !dim.is_end() && w.source.generator_at(c).is_some() {
            self.chunk_animals(g, w, c, &light, &mut out);
        }
        if Live::misses() != missing {
            // Animals at the edge look at the next chunk, which has just been asked for.
            g.populated.remove(dim, c);
            g.unpopulated.push((dim, c));
            return;
        }
        for m in out {
            if self.may_spawn(g, m.def().name, dim, [m.x, m.y, m.z], SpawnCause::Terrain) {
                self.add_mob(g, m);
            }
        }
        // `StructureTemplate.addEntitiesToWorld` and what pieces of structures add themselves
        for e in base.entities.iter() {
            let living = atomic_data::entity_id_by_name(data::strip(&e.id)).and_then(atomic_data::entity_def).is_some_and(crate::vanilla::entity_state::is_mob);
            if living && !mobs && !from_map {
                continue;
            }
            let mut nbt = crate::vanilla::nbt::parse_snbt_compound(&e.nbt).unwrap_or_default();
            if from_map {
                // The same file can be in several Worlds.
                let (old, new) = (nbt.remove("UUID"), Uuid::new_v4());
                self.load_entity_quietly(g, data::strip(&e.id), new, dim, e.pos, &nbt);
                if let (true, Some(old)) = (dim.is_end(), old.as_ref().and_then(super::fight::uuid)) {
                    if let Some(f) = g.fight_mut(dim).as_mut().filter(|f| f.dragon == Some(old)) {
                        f.dragon = Some(new);
                    }
                }
                continue;
            }
            for k in ["UUID", "Pos", "block_pos", "TileX", "TileY", "TileZ"] {
                nbt.remove(k);
            }
            let Some(id) = self.load_entity_quietly(g, data::strip(&e.id), Uuid::new_v4(), dim, e.pos, &nbt) else { continue };
            let b = g.birth_at(dim, e.pos, Reason::Structure);
            if let Some(m) = g.mobs.iter_mut().rev().find(|m| m.entity_id == id) {
                m.ext_mut().persistence_required |= m.def().name != "shulker";
                let mut r = Rng(m.uuid.as_u128() as u64);
                let data = crate::vanilla::villager::villager_mut(m).map(|v| (v.kind, v.profession));
                let _ = birth::be_born(m, &b, &mut birth::Group::default(), &mut r);
                if m.def().name == "villager" {
                    m.let_pick_up();
                }
                match (m.def().name, crate::vanilla::villager::villager_mut(m)) {
                    ("villager", Some(v)) => v.new_in_village = true,
                    ("zombie_villager", Some(v)) if nbt.get("VillagerData").is_some() => (v.kind, v.profession) = data.unwrap_or_default(),
                    _ => {}
                }
            }
        }
    }

    fn chunk_animals(&self, g: &TenantInner, w: &TenantWorld, c: ChunkPos, light: &Light, out: &mut Vec<WorldMob>) {
        let (x0, z0) = (c.x * 16, c.z * 16);
        let b = w.biome(BlockPos::new(x0, w.dimension.max_y(), z0));
        let list = biome_mobs(b, 1);
        if list.is_empty() {
            return;
        }
        let mut r = WorldgenRandom::legacy(0);
        r.set_decoration_seed(w.seed as i64, x0, z0);
        let mut lr = Rng(w.seed ^ (c.x as u64) << 32 ^ c.z as u32 as u64);
        let p = biome::info(b).spawn_probability;
        while r.next_f32() < p {
            let Some(e) = pick(list, |n| r.next_int(n)) else { continue };
            let n = e.min + r.next_int(1 + e.max - e.min);
            let (mut x, mut z) = (x0 + r.next_int(16), z0 + r.next_int(16));
            let (sx, sz) = (x, z);
            let mut born = birth::Group::default();
            for _ in 0..n {
                let mut done = false;
                for _ in 0..4 {
                    if done {
                        break;
                    }
                    let kind = if matches!(name(e.kind), "ocelot" | "parrot") { HeightmapKind::MotionBlocking } else { HeightmapKind::MotionBlockingNoLeaves };
                    let q = top_position(w, e.kind, kind, x, z);
                    if placement_ok(w, e.kind, q) {
                        let width = atomic_data::entity_def(e.kind).map_or(0.6, |d| d.width as f64);
                        let at = [
                            (x as f64).clamp(x0 as f64 + width, x0 as f64 + 16.0 - width),
                            q.y as f64,
                            (z as f64).clamp(z0 as f64 + width, z0 as f64 + 16.0 - width),
                        ];
                        let cell = BlockPos::new(at[0].floor() as i32, q.y, at[2].floor() as i32);
                        if !block_collisions(w, &spawn_box(e.kind, at)).is_empty() || !rules(w, e.kind, cell, light, false, &mut lr) {
                            // vanilla skips the move to the next position here
                            continue;
                        }
                        let mut m = WorldMob::new(self.alloc_entity_id(), Uuid::new_v4(), e.kind, w.dimension, at[0], at[1], at[2]);
                        m.yaw = r.next_f32() * 360.0;
                        if free_of_liquid(w, &m) {
                            let b = g.birth_at(w.dimension, at, Reason::ChunkGeneration);
                            let _ = birth::be_born(&mut m, &b, &mut born, &mut lr);
                            out.push(m);
                            done = true;
                        }
                    }
                    x += r.next_int(5) - r.next_int(5);
                    z += r.next_int(5) - r.next_int(5);
                    while x < x0 || x >= x0 + 16 || z < z0 || z >= z0 + 16 {
                        x = sx + r.next_int(5) - r.next_int(5);
                        z = sz + r.next_int(5) - r.next_int(5);
                    }
                }
            }
        }
    }
}

/// `NaturalSpawner.getTopNonCollidingPos`
fn top_position(w: &TenantWorld, kind: u16, map: HeightmapKind, x: i32, z: i32) -> BlockPos {
    let mut p = BlockPos::new(x, w.height(map, x, z), z);
    if w.dimension.is_nether() {
        while !blocks::is_air(w.get_block(p)) && p.y > w.dimension.min_y() {
            p.y -= 1;
        }
        while blocks::is_air(w.get_block(p)) && p.y > w.dimension.min_y() {
            p.y -= 1;
        }
        p.y += 1;
    }
    // ON_GROUND.adjustSpawnPosition: into blocks one can stand in, like snow or plants
    let below = rel(p, Dir::Down);
    let t = super::path::state_type(w.get_block(below));
    let through = !matches!(t, super::path::PathType::Blocked | super::path::PathType::Fence | super::path::PathType::Leaves);
    if through && !matches!(name(kind), "strider") && state_bits::fluid_kind(w.get_block(below)) == 0 {
        below
    } else {
        p
    }
}

/// `checkSpawnObstruction`: water mobs spawn in water, the rest where it is dry.
/// `Level.isUnobstructed(entity)`: nothing living and no vehicle in the way.
pub(super) fn unobstructed(g: &TenantInner, m: &WorldMob) -> bool {
    let b = crate::vanilla::dispenser::mob_box(m);
    let dim = m.dimension;
    !g.mobs.iter().any(|o| (o.x - m.x).abs() < 8.0 && o.dimension == dim && o.health > 0.0 && crate::vanilla::dispenser::mob_box(o).intersects(&b))
        && !g.players.values().any(|p| p.dimension == dim && p.gamemode != 3 && crate::vanilla::player_move::bb(p).intersects(&b))
        && !g.vehicles.iter().any(|v| {
            let d = atomic_data::entity_def(v.entity_type_id).map_or((0.98, 0.7), |d| (d.width as f64, d.height as f64));
            v.dimension == dim && Aabb::of_entity(v.x, v.y, v.z, d.0, d.1).intersects(&b)
        })
}

pub(super) fn free_of_liquid(w: &TenantWorld, m: &WorldMob) -> bool {
    if matches!(
        m.def().category,
        MobCategory::WaterCreature | MobCategory::WaterAmbient | MobCategory::UndergroundWater | MobCategory::Axolotls
    ) || matches!(m.def().name, "drowned" | "guardian" | "elder_guardian" | "strider")
    {
        return true;
    }
    let (wd, h, _) = super::dims(m);
    let b = Aabb::of_entity(m.x, m.y, m.z, wd, h);
    let r = |lo: f64, hi: f64| lo.floor() as i32..=(hi.ceil() as i32 - 1);
    !r(b.min[0], b.max[0])
        .any(|x| r(b.min[1], b.max[1]).any(|y| r(b.min[2], b.max[2]).any(|z| state_bits::fluid_kind(w.get_block(BlockPos::new(x, y, z))) != 0)))
}

/// `PathfinderMob.checkSpawnRules`: the walk target value has to be at least zero.
fn likes(w: &TenantWorld, m: &WorldMob, l: &Light) -> bool {
    let p = BlockPos::new(m.x.floor() as i32, m.y.floor() as i32, m.z.floor() as i32);
    match m.def().category {
        MobCategory::Monster => {
            if matches!(m.def().name, "piglin" | "hoglin" | "zombified_piglin" | "drowned" | "guardian" | "slime" | "magma_cube" | "ghast" | "warden" | "creaking") {
                return true;
            }
            let raw = raw(w, p, l.dark & 0xFF) as f32 / 15.0;
            let f = raw / (4.0 - 3.0 * raw);
            let ambient = if w.dimension.is_nether() { 0.1 } else { 0.0 };
            -(f + (1.0 - f) * ambient - 0.5) >= 0.0
        }
        _ => true,
    }
}

/// Categories (one bit each) of which something might spawn in a chunk. Groups begin at most 5 blocks from it, and go on
/// only once they know what they are, so the biomes around decide.
fn categories_at(g: &mut TenantInner, dim: Dimension, c: ChunkPos, players: &[(f64, f64, f64)]) -> u8 {
    static HOMES: OnceLock<[u128; 7]> = OnceLock::new();
    const ALL: u8 = 0x7F;
    let spawn = g.spawn_point(dim);
    let Some(w) = g.world_for(dim) else { return 0 };
    let known = w.spawnable.get(&c).filter(|_| w.pinned.contains_key(&c)).copied();
    if known.is_none() && w.spawn_structures(c).is_none() {
        return 0;
    }
    // Close to a player or the world spawn a group skips places, and can begin further away.
    let (x, z) = ((c.x * 16 + 8) as f64, (c.z * 16 + 8) as f64);
    let near = |px: f64, pz: f64| (px - x).powi(2) + (pz - z).powi(2) < 48.0 * 48.0;
    if near(spawn.x as f64, spawn.z as f64) || players.iter().any(|p| near(p.0, p.2)) || !w.painted.is_empty() {
        return ALL;
    }
    if let Some(m) = known {
        return m;
    }
    let Some(biomes) = w.biomes_around(c) else { return ALL };
    let homes = HOMES.get_or_init(|| {
        let lives = |cat: usize, b: &usize| !biome_mobs(*b as u8, cat).is_empty();
        std::array::from_fn(|cat| (0..biome::BIOME_COUNT).filter(|b| lives(cat, b)).fold(0, |m, b| m | 1 << b))
    });
    let all = homes.iter().enumerate().fold(0, |m, (i, h)| m | ((h & biomes != 0) as u8) << i);
    g.world_for_mut(dim).spawnable.insert(c, all);
    all
}

/// `NaturalSpawner.mobsAt`: the biome's mobs unless a structure has its own.
fn mobs_at(
    w: &TenantWorld,
    cat: usize,
    p: BlockPos,
    r: &mut Rng,
    structures: &References,
) -> Option<Cow<'static, [Entry]>> {
    let category = CATEGORIES[cat].0;
    for (def, starts) in structures {
        if !starts.iter().any(|s| s.bb.contains(p)) {
            continue;
        }
        let Some(v) = data::get(&format!("worldgen/structure/{}", def.name)) else { continue };
        let o = &v["spawn_overrides"][category];
        if o.is_null() {
            continue;
        }
        let pieces = o["bounding_box"] == "piece";
        let nether_bricks = def.name == "fortress" && is(w, rel(p, Dir::Down), "nether_bricks");
        let inside = starts.iter().any(|s| {
            s.bb.contains(p) && (!pieces || nether_bricks || s.pieces.iter().any(|x| x.bb.contains(p)))
        });
        if inside {
            return Some(Cow::Owned(entries(&o["spawns"])));
        }
    }
    let b = w.biome(p);
    if category == "water_ambient" && matches!(biome::biome_name(b), "river" | "frozen_river") && r.f32() < 0.98 {
        return None;
    }
    Some(Cow::Borrowed(biome_mobs(b, cat)))
}

/// `VillagerType.byBiome` at a place.
pub fn kind_at(g: &TenantInner, dim: Dimension, p: [f64; 3]) -> u8 {
    let p = BlockPos::new(p[0].floor() as i32, p[1].floor() as i32, p[2].floor() as i32);
    g.world_for(dim).map_or(2, |w| super::villagers::kind_of_biome(w.biome(p)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_group_is_larger_than_expected() {
        let of_biomes = (0..biome::BIOME_COUNT).flat_map(|b| (0..7).flat_map(move |cat| biome_mobs(b as u8, cat)).copied());
        let of_structures = atomic_world::worldgen::structure::defs().iter().flat_map(|d| {
            let v = data::require(&format!("worldgen/structure/{}", d.name));
            v["spawn_overrides"].as_object().unwrap().values().flat_map(|o| entries(&o["spawns"]))
        });
        assert_eq!(of_biomes.chain(of_structures).map(|e| e.max).max(), Some(MOST_STEPS));
    }

    #[test]
    fn rooms_are_those_of_the_players_nearby() {
        let mut r = Rng(7);
        let mut at = |n: i32| (0..n).map(|_| (r.f64() * 900.0 - 450.0, 70.0, r.f64() * 900.0 - 450.0)).collect::<Vec<_>>();
        let players = at(37);
        let mut count: Vec<i32> = (0..37).map(|i| i * 3 % 11).collect();
        let mut rooms = Rooms::new(&players, count.iter().map(|c| 10 - c));
        for (x, z) in (-30..30).flat_map(|x| (-30..30).map(move |z| (x, z))) {
            let near = |p: &(f64, f64, f64)| ((x * 16 + 8) as f64 - p.0).abs() <= 136.0 && ((z * 16 + 8) as f64 - p.2).abs() <= 136.0;
            let least = players.iter().zip(&count).filter(|p| near(p.0)).map(|p| 10 - p.1).min().unwrap_or(i32::MAX);
            assert_eq!(rooms.at(ChunkPos::new(x, z)), least);
            if (x + z) % 7 == 0 {
                rooms.take(ChunkPos::new(x, z), 2);
                players.iter().zip(&mut count).filter(|p| near(p.0)).for_each(|p| *p.1 += 2);
            }
        }
    }
}

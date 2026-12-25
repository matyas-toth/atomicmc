//! `NaturalSpawner`: mobs appearing around players, animals coming with new chunks, and
//! `finalizeSpawn` of what gets spawned.

use super::{index_of, Rng};
use crate::mob_ai::{MobExtra, WorldMob};
use crate::tenant::{TenantInner, TenantRuntime};
use crate::vanilla::gamerules::rule;
use atomic_data::{state_bits, MobCategory};
use atomic_protocol::items::ItemStack;
use atomic_protocol::packets::*;
use atomic_protocol::types::BlockPos;
use atomic_world::source::Live;
use atomic_world::overlay::TenantWorld;
use atomic_world::physics::{block_collisions, Aabb};
use atomic_world::vredstone::{is_conductor, rel, tagged, Dir};
use atomic_world::worldgen::level::HeightmapKind;
use atomic_world::worldgen::random::{slime_chunk_random, RandomSource, WorldgenRandom};
use atomic_world::worldgen::{biome, data};
use atomic_world::{blocks, ChunkPos, Dimension};
use rustc_hash::FxHashMap;
use std::sync::OnceLock;
use uuid::Uuid;

/// Chunks of a tenant that already got their structure mobs and animals, one bit each.
#[derive(Debug, Default)]
pub struct Populated {
    regions: FxHashMap<(u8, i32, i32), Box<[u32; 32]>>,
    enabled: bool,
}

impl Populated {
    pub fn load(enabled: bool, saved: &[(u8, i32, i32, Vec<u32>)]) -> Self {
        let regions = saved.iter().filter_map(|(d, x, z, b)| Some(((*d, *x, *z), Box::new(b.as_slice().try_into().ok()?)))).collect();
        Populated { regions, enabled }
    }

    pub fn save(&self) -> Vec<(u8, i32, i32, Vec<u32>)> {
        self.regions.iter().map(|(k, b)| (k.0, k.1, k.2, b.to_vec())).collect()
    }

    pub fn has(&self, dim: Dimension, c: ChunkPos) -> bool {
        !self.enabled
            || self.regions.get(&(dim as u8, c.x >> 5, c.z >> 5)).is_some_and(|b| b[(c.z & 31) as usize] >> (c.x & 31) & 1 != 0)
    }

    /// False when the chunk was there before.
    fn insert(&mut self, dim: Dimension, c: ChunkPos) -> bool {
        if self.has(dim, c) {
            return false;
        }
        self.regions.entry((dim as u8, c.x >> 5, c.z >> 5)).or_default()[(c.z & 31) as usize] |= 1 << (c.x & 31);
        true
    }

    fn remove(&mut self, dim: Dimension, c: ChunkPos) {
        if let Some(b) = self.regions.get_mut(&(dim as u8, c.x >> 5, c.z >> 5)) {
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
fn valid_floor(st: u16, kind: u16) -> bool {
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
fn empty_enough(st: u16, kind: u16) -> bool {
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
fn placement_ok(w: &TenantWorld, kind: u16, p: BlockPos) -> bool {
    let st = w.get_block(p);
    let up = w.get_block(rel(p, Dir::Up));
    match name(kind) {
        "axolotl" | "cod" | "dolphin" | "drowned" | "guardian" | "elder_guardian" | "pufferfish" | "salmon" | "squid" | "tropical_fish"
        | "glow_squid" => state_bits::fluid_kind(st) == 1 && !is_conductor(up),
        "strider" => state_bits::fluid_kind(st) == 2,
        "evoker" | "fox" | "illusioner" | "panda" | "phantom" | "shulker" | "trader_llama" | "vex" | "vindicator" | "warden" => true,
        _ => valid_floor(w.get_block(rel(p, Dir::Down)), kind) && empty_enough(st, kind) && empty_enough(up, kind),
    }
}

struct Light {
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
    let limit = if w.dimension == Dimension::TheNether { 15 } else { 0 };
    if limit < 15 && block as i32 > limit {
        return false;
    }
    let b = if l.thunder { (sky as i32 - 10).max(block as i32) } else { (sky as i32 - l.dark).max(block as i32) };
    b <= match w.dimension {
        Dimension::TheNether => 7,
        Dimension::TheEnd => 15,
        Dimension::Overworld => r.int(8),
    }
}

/// `SpawnPlacements.checkSpawnRules`; `natural` is false for animals coming with a chunk.
fn rules(w: &TenantWorld, kind: u16, p: BlockPos, l: &Light, natural: bool, r: &mut Rng) -> bool {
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

impl TenantRuntime {
    /// One mob from the natural spawner, spawners, eggs and splitting.
    pub(crate) fn spawn_mob_at(&self, g: &mut TenantInner, kind: &str, dim: Dimension, p: [f64; 3], yaw: f32) -> Option<i32> {
        let kind = atomic_data::entity_id_by_name(kind)?;
        let mut m = WorldMob::new(self.alloc_entity_id(), Uuid::new_v4(), kind, dim, p[0], p[1], p[2]);
        m.yaw = yaw;
        Some(self.add_mob(g, m))
    }

    pub(crate) fn add_mob(&self, g: &mut TenantInner, m: WorldMob) -> i32 {
        let id = m.entity_id;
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
        let (kind, dim, p, color) = (m.entity_type_id, m.dimension, [m.x, m.y, m.z], m.color);
        let mut baby = WorldMob::new(self.alloc_entity_id(), Uuid::new_v4(), kind, dim, p[0], p[1], p[2]);
        baby.age = -24000;
        baby.is_baby = true;
        baby.color = color;
        if let MobExtra::Tamed { owner_eid } = m.extra {
            baby.extra = MobExtra::Tamed { owner_eid };
            baby.owner_uuid = m.owner_uuid;
        }
        // The one who fed either of them had a hand in it.
        let feeder = [i, j].iter().find_map(|k| g.mobs[*k].keep.as_ref()?.love_cause);
        for k in [i, j] {
            g.mobs[k].age = 6000;
            g.mobs[k].love_ticks = 0;
        }
        let child = crate::vanilla::advancements::mob_subject(&baby);
        self.add_mob(g, baby);
        let feeder = feeder.and_then(|u| g.players.values().find(|p| p.uuid == u)).map(|p| p.entity_id);
        if let Some(p) = feeder {
            self.award_custom(g, p, "animals_bred", 1);
        }
        if let (Some(p), Some(x), Some(y)) = (feeder, g.subject(a), g.subject(b)) {
            use crate::vanilla::advancements::about;
            self.criterion(g, p, "bred_animals", &|g, w, me| {
                let is = |k: &str, s| about(g, &w[k], s, me.pos);
                is("child", &child) && (is("parent", &x) && is("partner", &y) || is("parent", &y) && is("partner", &x))
            });
        }
        g.to_watchers(a, encode_entity_event(a, 18, self.compression()));
        if g.gamerules.get_bool(rule::DO_MOB_LOOT) {
            let xp = g.world_for_mut(dim).rand_int(7) as i32 + 1;
            self.award_xp_locked(g, dim, (p[0], p[1], p[2]), xp);
        }
        g.survival_dirty = true;
    }

    fn light(&self, g: &TenantInner) -> Light {
        let dark = crate::tenant::sky_darken_and_angle(g).0;
        let moon = (g.meta.time_of_day / 24_000).rem_euclid(8) as i32;
        Light { dark: dark | moon << 8, thunder: g.thundering, difficulty: g.settings.difficulty, spawner: false }
    }

    /// Whether a mob spawner may put a mob at `at`: room, light and what its data asks for.
    pub(crate) fn spawner_position(&self, g: &TenantInner, dim: Dimension, kind: &str, at: [f64; 3], custom: Option<&crate::vanilla::nbt::Compound>) -> bool {
        let (Some(id), Some(w)) = (atomic_data::entity_id_by_name(kind), g.world_for(dim)) else { return false };
        if !block_collisions(w, &spawn_box(id, at)).is_empty() {
            return false;
        }
        let p = BlockPos::new(at[0].floor() as i32, at[1].floor() as i32, at[2].floor() as i32);
        let mut light = self.light(g);
        light.spawner = true;
        if dim != Dimension::Overworld {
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
        if !g.gamerules.get_bool(rule::DO_MOB_SPAWNING) {
            return;
        }
        let mut light = self.light(g);
        let moon = light.dark >> 8;
        let mut r = Rng(now.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ self.tenant_hash);
        for dim in [Dimension::Overworld, Dimension::TheNether, Dimension::TheEnd] {
            let players: Vec<(f64, f64, f64)> =
                g.players.values().filter(|p| p.dimension == dim && p.gamemode != 3).map(|p| (p.x, p.y, p.z)).collect();
            if players.is_empty() {
                continue;
            }
            light.dark = if dim == Dimension::Overworld { light.dark & 0xFF } else { 0 } | moon << 8;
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
            let range = g.settings.view_distance.clamp(2, 8);
            let mut chunks: Vec<ChunkPos> = Vec::new();
            for p in &players {
                let c = ChunkPos::from_block(p.0.floor() as i32, p.2.floor() as i32);
                for x in -range..=range {
                    for z in -range..=range {
                        let q = ChunkPos::new(c.x + x, c.z + z);
                        let (dx, dz) = ((q.x * 16 + 8) as f64 - p.0, (q.z * 16 + 8) as f64 - p.2);
                        // playerIsCloseEnoughForSpawning: 128 blocks from the chunk centre
                        if dx * dx + dz * dz < 16384.0 && (players.len() == 1 || !chunks.contains(&q)) {
                            chunks.push(q);
                        }
                    }
                }
            }
            for (ci, cat) in CATEGORIES.iter().enumerate() {
                let hostile = ci == 0;
                let allowed = if hostile { g.settings.spawn_monsters && light.difficulty > 0 } else { g.settings.spawn_animals };
                if !allowed || now % cat.3 != 0 {
                    continue;
                }
                let start = r.int(chunks.len() as i32) as usize;
                for k in 0..chunks.len() {
                    let c = chunks[(start + k) % chunks.len()];
                    let mut room = i32::MAX;
                    for (i, p) in players.iter().enumerate() {
                        if ((c.x * 16 + 8) as f64 - p.0).abs() <= 136.0 && ((c.z * 16 + 8) as f64 - p.2).abs() <= 136.0 {
                            room = room.min(cat.2 - count[i][ci]);
                        }
                    }
                    if room <= 0 || room == i32::MAX {
                        continue;
                    }
                    let made = self.spawn_in_chunk(g, dim, c, ci, room, &players, &light, &mut r);
                    if made > 0 {
                        for (i, p) in players.iter().enumerate() {
                            if ((c.x * 16 + 8) as f64 - p.0).abs() <= 136.0 && ((c.z * 16 + 8) as f64 - p.2).abs() <= 136.0 {
                                count[i][ci] += made;
                            }
                        }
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
        let Some(w) = g.world_for(dim).filter(|w| w.is_ready(c)) else { return 0 };
        // getRandomPosWithin
        let (x, z) = (c.x * 16 + r.int(16), c.z * 16 + r.int(16));
        let top = w.height(HeightmapKind::WorldSurface, x, z) + 1;
        let y = dim.min_y() + r.int(top - dim.min_y() + 1);
        if y < dim.min_y() + 1 || is_conductor(w.get_block(BlockPos::new(x, y, z))) {
            return 0;
        }
        let spawn = g.spawn_point();
        let mut made = 0;
        for _ in 0..3 {
            let (mut px, mut pz) = (x, z);
            let mut entry: Option<Entry> = None;
            let mut n = (r.f32() * 4.0).ceil() as i32;
            let mut group = 0;
            let mut leader: Option<WorldMob> = None;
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
                let near_spawn = dim == Dimension::Overworld && {
                    let s = [spawn.x as f64 + 0.5, spawn.y as f64 + 0.5, spawn.z as f64 + 0.5];
                    (s[0] - at[0]).powi(2) + (s[1] - at[1]).powi(2) + (s[2] - at[2]).powi(2) < 576.0
                };
                if d2 <= 576.0 || near_spawn {
                    continue;
                }
                let Some(w) = g.world_for(dim).filter(|w| w.is_ready(ChunkPos::from_block(px, pz))) else { continue };
                let list = mobs_at(w, cat, p, r);
                let e = match entry {
                    Some(e) => e,
                    None => {
                        let Some(e) = list.as_ref().and_then(|l| pick(l, |n| r.int(n))) else { break };
                        n = e.min + r.int(1 + e.max - e.min);
                        entry = Some(e);
                        e
                    }
                };
                let in_list = list.is_some_and(|l| l.iter().any(|x| x.kind == e.kind));
                if d2 > 128.0 * 128.0
                    || !in_list
                    || !placement_ok(w, e.kind, p)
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
                finalize(&mut m, light.difficulty, leader.as_ref(), r);
                leader.get_or_insert_with(|| WorldMob::clone_look(&m));
                let kind = name(e.kind);
                self.add_mob(g, m);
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
        let light = self.light(g);
        let animals = g.settings.spawn_animals && g.gamerules.get_bool(rule::DO_MOB_SPAWNING);
        let Some(w) = g.world_for(dim) else { return };
        let base = w.base(c);
        let mut out = Vec::new();
        if animals && dim != Dimension::TheEnd && w.source.generator().is_some() {
            self.chunk_animals(w, c, &light, &mut out);
        }
        if Live::misses() != missing {
            // Animals at the edge look at the next chunk, which has just been asked for.
            g.populated.remove(dim, c);
            g.unpopulated.push((dim, c));
            return;
        }
        for m in out {
            self.add_mob(g, m);
        }
        // `StructureTemplate.addEntitiesToWorld` and what pieces of structures add themselves
        for e in base.entities.iter() {
            let mut nbt = crate::vanilla::nbt::parse_snbt_compound(&e.nbt).unwrap_or_default();
            for k in ["UUID", "Pos", "block_pos", "TileX", "TileY", "TileZ"] {
                nbt.remove(k);
            }
            let Some(id) = self.load_entity_quietly(g, data::strip(&e.id), Uuid::new_v4(), dim, e.pos, &nbt) else { continue };
            let biome = kind_at(g, dim, e.pos);
            if let Some(m) = g.mobs.iter_mut().rev().find(|m| m.entity_id == id) {
                m.ext_mut().persistence_required |= m.def().name != "shulker";
                let mut r = Rng(m.uuid.as_u128() as u64);
                finalize(m, light.difficulty, None, &mut r);
                if m.def().name == "villager" {
                    m.let_pick_up();
                }
                match (m.def().name, crate::vanilla::villager::villager_mut(m)) {
                    ("villager", Some(v)) => v.new_in_village = true,
                    ("zombie_villager", Some(v)) if nbt.get("VillagerData").is_none() => v.kind = biome,
                    _ => {}
                }
            }
        }
    }

    fn chunk_animals(&self, w: &TenantWorld, c: ChunkPos, light: &Light, out: &mut Vec<WorldMob>) {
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
            let mut leader: Option<WorldMob> = None;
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
                            finalize(&mut m, light.difficulty, leader.as_ref(), &mut lr);
                            leader.get_or_insert_with(|| WorldMob::clone_look(&m));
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
    if w.dimension == Dimension::TheNether {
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
fn unobstructed(g: &TenantInner, m: &WorldMob) -> bool {
    let b = crate::vanilla::dispenser::mob_box(m);
    let dim = m.dimension;
    !g.mobs.iter().any(|o| o.dimension == dim && o.health > 0.0 && (o.x - m.x).abs() < 8.0 && crate::vanilla::dispenser::mob_box(o).intersects(&b))
        && !g.players.values().any(|p| p.dimension == dim && p.gamemode != 3 && crate::vanilla::player_move::bb(p).intersects(&b))
        && !g.vehicles.iter().any(|v| {
            let d = atomic_data::entity_def(v.entity_type_id).map_or((0.98, 0.7), |d| (d.width as f64, d.height as f64));
            v.dimension == dim && Aabb::of_entity(v.x, v.y, v.z, d.0, d.1).intersects(&b)
        })
}

fn free_of_liquid(w: &TenantWorld, m: &WorldMob) -> bool {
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
            let ambient = if w.dimension == Dimension::TheNether { 0.1 } else { 0.0 };
            -(f + (1.0 - f) * ambient - 0.5) >= 0.0
        }
        _ => true,
    }
}

/// `NaturalSpawner.mobsAt`: the biome's mobs unless a structure has its own.
fn mobs_at(w: &TenantWorld, cat: usize, p: BlockPos, r: &mut Rng) -> Option<Vec<Entry>> {
    let category = CATEGORIES[cat].0;
    if let Some(g) = w.source.generator() {
        for (def, starts) in g.references(p.x >> 4, p.z >> 4).iter() {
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
                return Some(entries(&o["spawns"]));
            }
        }
    }
    let b = w.biome(p);
    if category == "water_ambient" && matches!(biome::biome_name(b), "river" | "frozen_river") && r.f32() < 0.98 {
        return None;
    }
    Some(biome_mobs(b, cat).to_vec())
}

fn stack(item: &str) -> ItemStack {
    ItemStack::new(atomic_data::item_id_by_name(item).unwrap_or(0) as i32, 1)
}

/// `VillagerType.byBiome` at a place.
pub fn kind_at(g: &TenantInner, dim: Dimension, p: [f64; 3]) -> u8 {
    let p = BlockPos::new(p[0].floor() as i32, p[1].floor() as i32, p[2].floor() as i32);
    g.world_for(dim).map_or(2, |w| super::villagers::kind_of_biome(w.biome(p)))
}

/// `finalizeSpawn`: babies, sizes, colours and equipment. `like` is the first mob of the group.
pub fn finalize(m: &mut WorldMob, difficulty: u8, like: Option<&WorldMob>, r: &mut Rng) {
    let n = m.def().name;
    // Attributes: a slightly random follow range
    let g = 0.114_85 * (r.f64() - r.f64());
    let _ = g;
    let mut equip = [ItemStack::EMPTY; 6];
    match n {
        "slime" | "magma_cube" => {
            let mut i = r.int(3);
            if i < 2 && r.f32() < 0.5 * difficulty as f32 / 3.0 {
                i += 1;
            }
            let size = 1u8 << i;
            m.extra = MobExtra::Slime { size };
            m.health = (size as f32).powi(2);
        }
        "sheep" => {
            // SheepColorSpawnRules of temperate biomes
            m.color = match r.int(100) {
                0..=4 => 15,
                5..=9 => 7,
                10..=14 => 8,
                15..=17 => 12,
                _ => {
                    if r.int(500) == 0 { 6 } else { 0 }
                }
            };
        }
        "skeleton" | "stray" | "bogged" => equip[0] = stack("bow"),
        "wither_skeleton" => equip[0] = stack("stone_sword"),
        "pillager" => equip[0] = stack("crossbow"),
        "vindicator" => equip[0] = stack("iron_axe"),
        "illusioner" => equip[0] = stack("bow"),
        "zombified_piglin" => equip[0] = stack("golden_sword"),
        "piglin" => equip[0] = stack(if r.f32() < 0.5 { "crossbow" } else { "golden_sword" }),
        "piglin_brute" => equip[0] = stack("golden_axe"),
        "vex" => equip[0] = stack("iron_sword"),
        "drowned" => {
            if r.f32() > 0.9 {
                equip[0] = stack(if r.int(16) < 10 { "trident" } else { "fishing_rod" });
            } else if r.f32() < 0.03 {
                equip[1] = stack("nautilus_shell");
            }
        }
        "zombie" | "zombie_villager" | "husk" => {
            if r.f32() < if difficulty == 3 { 0.05 } else { 0.01 } {
                equip[0] = stack(if r.int(3) == 0 { "iron_sword" } else { "iron_shovel" });
            }
        }
        _ => {}
    }
    if matches!(n, "zombie" | "zombie_villager" | "husk" | "drowned" | "zombified_piglin") {
        m.is_baby = r.f32() < 0.05;
    } else if matches!(m.def().category, MobCategory::Creature) && n != "wandering_trader" && !matches!(n, "strider") {
        // AgeableMobGroupData: 5% babies, never the first
        if like.is_some() && r.f32() <= 0.05 {
            m.age = -24000;
            m.is_baby = true;
        }
    }
    // populateDefaultEquipmentSlots
    if matches!(n, "zombie" | "zombie_villager" | "husk" | "skeleton" | "stray" | "bogged" | "wither_skeleton") && n != "wither_skeleton" {
        let special = if difficulty == 3 { 0.6 } else { 0.3 };
        if r.f32() < 0.15 * special {
            let mut tier = r.int(2);
            for _ in 0..3 {
                if r.f32() < 0.095 {
                    tier += 1;
                }
            }
            let stop = if difficulty == 3 { 0.1 } else { 0.25 };
            let mat = ["leather", "golden", "chainmail", "iron", "diamond"][tier.clamp(0, 4) as usize];
            for (k, part) in ["helmet", "chestplate", "leggings", "boots"].iter().enumerate() {
                if k > 0 && r.f32() < stop {
                    break;
                }
                equip[5 - k] = stack(&format!("{mat}_{part}"));
            }
        }
    }
    if equip.iter().any(|e| !e.is_empty()) {
        let mut all = [ItemStack::EMPTY; 8];
        all[..6].copy_from_slice(&equip);
        m.equipment = Some(Box::new(all));
    }
    if n == "chicken" {
        m.egg_time = 6000 + r.int(6000);
    }
}

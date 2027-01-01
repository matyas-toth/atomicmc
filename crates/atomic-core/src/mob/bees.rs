//! Bees and their hives (`Bee`, `BeehiveBlockEntity`): out for nectar, back with it, crops that grow
//! faster where they pass, and what happens to those who take their honey.

use super::goals::{half, MOVE};
use super::nav::bottom_center;
use super::special::Special;
use super::Cx;
use crate::mob_ai::WorldMob;
use crate::tenant::{TenantInner, TenantRuntime};
use crate::vanilla::nbt::{parse_snbt_compound, Compound, Tag};
use atomic_data::block_state::{get_property, with_property};
use atomic_data::{is_instance, BlockClass as C};
use atomic_protocol::types::BlockPos;
use atomic_world::physics::{collision_boxes_at, Aabb};
use atomic_world::poi::{Occupancy, BEEHIVE, BEE_NEST};
use atomic_world::section::SectionInterner;
use atomic_world::vredstone::{rel, tagged, Dir};
use atomic_world::{ChunkPos, Dimension};
use std::f64::consts::{FRAC_PI_2, PI};
use uuid::Uuid;

/// What a bee keeps in mind.
#[derive(Debug, Clone, Copy, Default)]
pub struct Bee {
    pub underwater: u8,
    pub stung: u16,
    pub hive: Option<BlockPos>,
    pub flower: Option<BlockPos>,
    /// `ticksWithoutNectarSinceExitingHive`, `stayOutOfHiveCountdown`
    pub empty_for: i32,
    pub stay_out: i32,
    /// `remainingCooldownBeforeLocatingNew...`
    next_hive: i32,
    next_flower: i32,
    pub crops: i32,
    pub nectar: bool,
    pub pollinating: bool,
    pub rolling: bool,
    /// Hives it could not get to (`blacklistedTargets`).
    given_up: [Option<BlockPos>; 3],
}

/// Goals of bees; none of them while it is angry.
#[derive(Debug, Clone, Copy)]
pub enum Buzz {
    Enter,
    CheckHive { last: i64 },
    CheckFlower { last: i64, wait: i64 },
    Pollinate { good: i32, all: i32, sang: i32, hover: Option<[f64; 3]> },
    Locate,
    ToHive { travelling: i32, stuck: i32, last: u64 },
    ToFlower { travelling: i32 },
    Grow,
    Wander,
}

pub fn traits(g: &Buzz) -> (u8, bool) {
    match g {
        Buzz::Pollinate { .. } => (MOVE, true),
        Buzz::ToHive { .. } | Buzz::ToFlower { .. } | Buzz::Wander => (MOVE, false),
        _ => (0, false),
    }
}

fn bee(c: &Cx) -> Bee {
    if let Special::Bee(b) = c.ai().special { b } else { Bee::default() }
}

fn bee_mut<'a>(c: &'a mut Cx) -> &'a mut Bee {
    let s = &mut c.aim().special;
    if !matches!(s, Special::Bee(_)) {
        *s = Special::Bee(Bee::default());
    }
    let Special::Bee(b) = s else { unreachable!() };
    b
}

/// The mind of a mob that is a bee.
pub fn mind(m: &mut WorldMob) -> Option<&mut Bee> {
    match m.ai.as_mut().map(|a| &mut a.special) {
        Some(Special::Bee(b)) => Some(b),
        _ => None,
    }
}

fn manhattan(a: BlockPos, b: BlockPos) -> i32 {
    (a.x - b.x).abs() + (a.y - b.y).abs() + (a.z - b.z).abs()
}

/// `BlockPos.closerThan`
fn closer(c: &Cx, p: BlockPos, d: f64) -> bool {
    let b = c.block();
    let sq = |a: i32, b: i32| ((a - b) as f64).powi(2);
    sq(b.x, p.x) + sq(b.y, p.y) + sq(b.z, p.z) < d * d
}

fn is_hive(st: u16) -> bool {
    is_instance(st, C::BeehiveBlock)
}

fn hive_valid(c: &Cx) -> bool {
    bee(c).hive.is_some_and(|h| closer(c, h, 48.0) && c.w().is_ready(ChunkPos::from_block(h.x, h.z)) && is_hive(c.state(h)))
}

fn raining(c: &Cx) -> bool {
    c.dim.is_overworld() && c.g.raining(c.dim)
}

fn dark_or_wet(c: &Cx) -> bool {
    c.dim.is_overworld() && (!c.bright_outside() || c.g.raining(c.dim))
}

fn wants_in(c: &Cx) -> bool {
    let b = bee(c);
    if b.stay_out > 0 || b.pollinating || b.stung > 0 || c.ai().target.is_some() {
        return false;
    }
    (b.empty_for > 3600 || dark_or_wet(c) || b.nectar) && !b.hive.is_some_and(|h| hive_valid(c) && fire_near(c.g, c.dim, h))
}

/// `BeehiveBlockEntity.isFireNearby`
fn fire_near(g: &TenantInner, dim: Dimension, p: BlockPos) -> bool {
    let Some(w) = g.world_for(dim) else { return false };
    let around = |v: i32| v - 1..=v + 1;
    around(p.x).any(|x| around(p.y).any(|y| around(p.z).any(|z| {
        let st = w.get_block(BlockPos::new(x, y, z));
        is_instance(st, C::FireBlock)
    })))
}

/// `Bee.attractsBees`
fn attracts(st: u16) -> bool {
    tagged(st, "bee_attractive")
        && get_property(st, "waterlogged") != Some("true")
        && (atomic_data::block_def_for_state(st).name != "sunflower" || get_property(st, "half") == Some("upper"))
}

fn drop_hive(c: &mut Cx) {
    let b = bee_mut(c);
    b.hive = None;
    b.next_hive = 200;
}

fn drop_flower(c: &mut Cx) {
    let n = 20 + c.rng().int(41);
    let b = bee_mut(c);
    b.flower = None;
    b.next_flower = n;
}

/// `pathfindRandomlyTowards`
fn drift(c: &mut Cx, p: BlockPos) {
    let b = c.block();
    let to = bottom_center(p);
    let up = match p.y - b.y {
        v if v > 2 => 4,
        v if v < -2 => -4,
        _ => 0,
    };
    let far = manhattan(b, p);
    let (h, v) = if far < 15 { (far / 2, far / 2) } else { (6, 8) };
    if let Some(q) = c.air_pos_towards(h, v, up, to, PI / 10.0) {
        c.aim().nav.visited_mult = 0.5;
        c.go_to(q, 1.0);
    }
}

fn reached_hive(c: &Cx, p: BlockPos) -> bool {
    closer(c, p, 2.0) || c.ai().nav.path.as_ref().is_some_and(|q| q.target == p && q.reached && q.done())
}

pub fn can_use(c: &mut Cx, g: &mut Buzz) -> bool {
    if let Buzz::Wander = g {
        return c.ai().nav.done() && c.rng().int(10) == 0;
    }
    usable(c, g) && c.m().anger_ticks == 0
}

fn usable(c: &mut Cx, g: &mut Buzz) -> bool {
    let b = bee(c);
    match g {
        Buzz::Enter => {
            let Some(h) = b.hive.filter(|h| wants_in(c) && c.dist2([h.x as f64 + 0.5, h.y as f64 + 0.5, h.z as f64 + 0.5]) < 4.0) else { return false };
            if !hive_valid(c) {
                return false;
            }
            if occupants(c.g, c.dim, h) < 3 {
                return true;
            }
            bee_mut(c).hive = None;
            false
        }
        Buzz::CheckHive { last } => c.now as i64 > *last + 100,
        Buzz::CheckFlower { last, wait } => c.now as i64 > *last + *wait,
        Buzz::Pollinate { .. } => {
            if b.next_flower > 0 || b.nectar || raining(c) {
                return false;
            }
            match nearby_flower(c) {
                Some(p) => {
                    bee_mut(c).flower = Some(p);
                    c.go_to([p.x as f64 + 0.5, p.y as f64 + 0.5, p.z as f64 + 0.5], 1.2f32 as f64);
                    true
                }
                None => {
                    let n = 20 + c.rng().int(41);
                    bee_mut(c).next_flower = n;
                    false
                }
            }
        }
        Buzz::Locate => b.next_hive == 0 && b.hive.is_none() && wants_in(c),
        Buzz::ToHive { .. } => {
            b.hive.is_some_and(|h| closer(c, h, 48.0) && c.m().home.is_none() && wants_in(c) && !reached_hive(c, h) && tagged(c.state(h), "beehives"))
        }
        Buzz::ToFlower { .. } => b.flower.is_some_and(|f| c.m().home.is_none() && b.empty_for > 600 && !closer(c, f, 2.0)),
        Buzz::Grow => b.crops < 10 && c.rng().f32() >= 0.3 && b.nectar && hive_valid(c),
        Buzz::Wander => false,
    }
}

pub fn continues(c: &mut Cx, g: &mut Buzz) -> bool {
    if let Buzz::Wander = g {
        return !c.ai().nav.done();
    }
    let on = match g {
        Buzz::Pollinate { good, .. } => {
            let b = bee(c);
            b.pollinating && b.flower.is_some() && !raining(c) && (*good <= 400 || c.rng().f32() < 0.2)
        }
        Buzz::ToHive { .. } | Buzz::ToFlower { .. } | Buzz::Grow => usable(c, g),
        _ => false,
    };
    on && c.m().anger_ticks == 0
}

pub fn start(c: &mut Cx, g: &mut Buzz) {
    match g {
        Buzz::Enter => {
            if let Some(h) = bee(c).hive {
                let (id, dim) = (c.id, c.dim);
                c.rt.enter_hive(c.g, id, dim, h);
                c.sync();
            }
        }
        Buzz::CheckHive { last } => {
            let b = bee(c);
            if b.hive.is_some_and(|h| c.w().is_ready(ChunkPos::from_block(h.x, h.z))) && !hive_valid(c) {
                drop_hive(c);
            }
            *last = c.now as i64;
        }
        Buzz::CheckFlower { last, wait } => {
            if bee(c).flower.is_some_and(|f| c.w().is_ready(ChunkPos::from_block(f.x, f.z)) && !attracts(c.state(f))) {
                drop_flower(c);
            }
            *last = c.now as i64;
            if *wait == 0 {
                *wait = 20 + c.rng().int(21) as i64;
            }
        }
        Buzz::Pollinate { good, all, sang, .. } => {
            (*good, *all, *sang) = (0, 0, 0);
            let b = bee_mut(c);
            b.pollinating = true;
            b.empty_for = 0;
        }
        Buzz::Locate => {
            bee_mut(c).next_hive = 200;
            locate(c);
        }
        Buzz::ToHive { travelling, stuck, .. } => (*travelling, *stuck) = (0, 0),
        Buzz::ToFlower { travelling } => *travelling = 0,
        Buzz::Grow => {}
        Buzz::Wander => wander(c),
    }
}

/// The hives nearby that have room, nearest first; those it could not get to come last.
fn locate(c: &mut Cx) {
    let at = c.block();
    c.index_pois(at, 20);
    let l: Vec<BlockPos> = c.w().pois_near(at, 20, Occupancy::Any, |k| k == BEEHIVE || k == BEE_NEST).iter().map(|p| p.pos).collect();
    let l: Vec<BlockPos> = l.into_iter().filter(|p| is_hive(c.state(*p)) && occupants(c.g, c.dim, *p) < 3).collect();
    let known = bee(c).given_up;
    let found = l.iter().find(|p| !known.contains(&Some(**p))).copied().or_else(|| {
        bee_mut(c).given_up = [None; 3];
        l.first().copied()
    });
    if found.is_some() {
        bee_mut(c).hive = found;
    }
}

fn wander(c: &mut Cx) {
    let b = bee(c);
    let p = c.pos();
    let limit = 48.0 - if b.hive.is_none() && b.flower.is_none() { 16.0 } else { 24.0 };
    let home = b.hive.filter(|h| hive_valid(c) && !closer(c, *h, limit));
    let (x, z) = match home {
        Some(h) => (h.x as f64 + 0.5 - p[0], h.z as f64 + 0.5 - p[2]),
        None => {
            let yaw = c.m().yaw * super::RAD;
            (-super::sin(yaw) as f64, super::cos(yaw) as f64)
        }
    };
    let to = c.hover_pos(8, 7, x, z, FRAC_PI_2, 3, 1).or_else(|| c.air_water_pos(8, 4, -2, x, z, FRAC_PI_2));
    if let Some(p) = to {
        let path = c.path_to_block(BlockPos::new(p[0].floor() as i32, p[1].floor() as i32, p[2].floor() as i32), 1);
        c.follow(path, 1.0);
    }
}

pub fn stop(c: &mut Cx, g: &mut Buzz) {
    match g {
        Buzz::Pollinate { good, .. } => {
            let done = *good > 400;
            let b = bee_mut(c);
            if done {
                b.nectar = true;
                b.empty_for = 0;
            }
            b.pollinating = false;
            b.next_flower = 200;
            c.aim().nav.stop();
        }
        Buzz::ToHive { travelling, stuck, .. } => {
            (*travelling, *stuck) = (0, 0);
            c.aim().nav.stop();
            c.aim().nav.visited_mult = 1.0;
        }
        Buzz::ToFlower { travelling } => {
            *travelling = 0;
            c.aim().nav.stop();
            c.aim().nav.visited_mult = 1.0;
        }
        _ => {}
    }
}

pub fn tick(c: &mut Cx, g: &mut Buzz) {
    let b = bee(c);
    match g {
        Buzz::Pollinate { good, all, sang, hover } => pollinate(c, good, all, sang, hover),
        Buzz::ToHive { travelling, stuck, last } => {
            let Some(h) = b.hive else { return };
            let give_up = |c: &mut Cx| {
                bee_mut(c).given_up = [b.given_up[1], b.given_up[2], Some(h)];
                drop_hive(c);
            };
            *travelling += 1;
            if *travelling > half(2400) {
                give_up(c);
            } else if c.ai().nav.done() {
                if !closer(c, h, 16.0) {
                    if closer(c, h, 48.0) { drift(c, h) } else { drop_hive(c) }
                    return;
                }
                let near = if closer(c, h, 3.0) { 1 } else { 2 };
                c.aim().nav.visited_mult = 10.0;
                c.go_to_within([h.x as f64, h.y as f64, h.z as f64], near, 1.0);
                let Some(p) = c.ai().nav.path.as_ref().filter(|p| p.reached) else { return give_up(c) };
                let same = p.nodes.iter().fold(p.nodes.len() as u64 | 1, |k, n| {
                    (k ^ (n.x as u64) << 42 ^ (n.y as u64 & 0xFFFF) << 21 ^ n.z as u32 as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
                });
                if same == *last {
                    *stuck += 1;
                    if *stuck > 60 {
                        drop_hive(c);
                        *stuck = 0;
                    }
                } else {
                    *last = same;
                }
            }
        }
        Buzz::ToFlower { travelling } => {
            let Some(f) = b.flower else { return };
            *travelling += 1;
            if *travelling > half(2400) {
                drop_flower(c);
            } else if c.ai().nav.done() {
                if closer(c, f, 48.0) { drift(c, f) } else { drop_flower(c) }
            }
        }
        Buzz::Grow => grow(c),
        _ => {}
    }
}

fn pollinate(c: &mut Cx, good: &mut i32, all: &mut i32, sang: &mut i32, hover: &mut Option<[f64; 3]>) {
    let Some(f) = bee(c).flower else { return };
    *all += 1;
    if *all > 600 {
        drop_flower(c);
        let b = bee_mut(c);
        b.pollinating = false;
        b.next_flower = 200;
        return;
    }
    let mut mid = bottom_center(f);
    mid[1] += 0.6f32 as f64;
    let go = |c: &mut Cx, p: [f64; 3]| c.aim().mv.to(p, 0.35f32 as f64);
    if c.dist2(mid) > 1.0 {
        *hover = Some(mid);
        go(c, mid);
        return;
    }
    let at = *hover.get_or_insert(mid);
    let mut moves = true;
    if c.dist2(at) <= 0.01 {
        if c.rng().int(25) == 0 {
            let r = c.rng();
            let mut off = || ((r.f32() * 2.0 - 1.0) * 0.333_333_34) as f64;
            let (x, z) = (off(), off());
            *hover = Some([mid[0] + x, mid[1], mid[2] + z]);
            c.aim().nav.stop();
        } else {
            moves = false;
        }
        let n = c.name();
        c.look_at(mid, super::control::head_speed(n), super::control::max_head_pitch(n));
    }
    if let Some(p) = hover.filter(|_| moves) {
        go(c, p);
    }
    *good += 1;
    if c.rng().f32() < 0.05 && *good > *sang + 60 {
        *sang = *good;
        c.sound("entity.bee.pollinate", 1.0, 1.0);
    }
}

/// `findNearbyFlower`: the nearest one it can get to within five blocks each way.
fn nearby_flower(c: &mut Cx) -> Option<BlockPos> {
    let b = c.block();
    let mut l: Vec<(i32, BlockPos)> = Vec::new();
    for x in -5..=5 {
        for y in -5..=5 {
            for z in -5..=5 {
                let q = BlockPos::new(b.x + x, b.y + y, b.z + z);
                if c.w().is_ready(ChunkPos::from_block(q.x, q.z)) && attracts(c.state(q)) {
                    l.push((manhattan(b, q), q));
                }
            }
        }
    }
    l.sort_by_key(|e| e.0);
    // Most flowers around can be reached or none can.
    l.into_iter().take(8).map(|e| e.1).find(|q| c.path_to_block(*q, 1).is_some_and(|p| p.reached))
}

/// `BeeGrowCropGoal`
fn grow(c: &mut Cx) {
    if c.rng().int(half(30)) != 0 {
        return;
    }
    let b = c.block();
    for d in 1..=2 {
        let p = BlockPos::new(b.x, b.y - d, b.z);
        let st = c.state(p);
        if !tagged(st, "bee_growables") {
            continue;
        }
        let name = atomic_data::block_def_for_state(st).name;
        if matches!(name, "cave_vines" | "cave_vines_plant") {
            if get_property(st, "berries") == Some("false") {
                let new = with_property(st, "berries", "true").unwrap_or(st);
                ripens(c, p, new);
            }
            continue;
        }
        let Some(age) = get_property(st, "age").and_then(|v| v.parse::<u8>().ok()) else { continue };
        if let Some(new) = with_property(st, "age", &(age + 1).to_string()) {
            ripens(c, p, new);
        }
    }
}

fn ripens(c: &mut Cx, p: BlockPos, st: u16) {
    c.g.level_event(c.dim, 2011, p, 15, false, c.rt.compression());
    c.set_block(p, st, 3);
    bee_mut(c).crops += 1;
}

/// `Bee.customServerAiStep` and `aiStep`; false when it died of it.
pub fn step(c: &mut Cx) -> bool {
    let mut b = bee(c);
    b.underwater = if c.ai().in_water { b.underwater.saturating_add(1) } else { 0 };
    if b.underwater > 20 && !c.hurt_me(1.0, "drown") {
        return false;
    }
    if b.stung > 0 {
        b.stung = b.stung.saturating_add(1);
        if b.stung % 5 == 0 && c.rng().int((1200 - b.stung as i32).clamp(1, 1200)) == 0 {
            let hp = c.m().health;
            c.hurt_me(hp, "generic");
            return false;
        }
    }
    if !b.nectar {
        b.empty_for += 1;
    }
    b.stay_out = (b.stay_out - 1).max(0);
    b.next_hive = (b.next_hive - 1).max(0);
    b.next_flower = (b.next_flower - 1).max(0);
    b.rolling = c.m().anger_ticks > 0 && b.stung == 0 && c.target().is_some_and(|t| c.dist2_to(&t) < 4.0);
    c.aim().special = Special::Bee(b);
    if c.ai().tick_count % 20 == 0 && !hive_valid(c) {
        bee_mut(c).hive = None;
    }
    true
}

// ---------------------------------------------------------------------------------------------
// Hives
// ---------------------------------------------------------------------------------------------

/// `BeeReleaseStatus`
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Release {
    HoneyDelivered,
    Released,
    Emergency,
}

/// Keys of a bee a hive forgets (`IGNORED_BEE_TAGS`).
const FORGOTTEN: [&str; 26] = [
    "Air", "drop_chances", "equipment", "Brain", "CanPickUpLoot", "DeathTime", "fall_distance", "FallFlying", "Fire", "HurtByTimestamp", "HurtTime",
    "LeftHanded", "Motion", "NoGravity", "OnGround", "PortalCooldown", "Pos", "Rotation", "sleeping_pos", "CannotEnterHiveTicks",
    "TicksSincePollination", "CropsGrownSincePollination", "hive_pos", "Passengers", "leash", "UUID",
];

pub(crate) fn bees_of(c: &Compound) -> Vec<Compound> {
    match c.get("bees") {
        Some(Tag::List(l)) => l.iter().filter_map(Tag::as_compound).cloned().collect(),
        _ => Vec::new(),
    }
}

/// `getOccupantCount`
fn occupants(g: &TenantInner, dim: Dimension, p: BlockPos) -> usize {
    if let Some(e) = g.block_entity_extra.get(&(dim, p)) {
        return if let Some(Tag::List(l)) = e.get("bees") { l.len() } else { 0 };
    }
    if g.block_entities.contains_key(&(dim, p)) {
        return 0;
    }
    let base = g.world_for(dim).map(|w| w.base(ChunkPos::from_block(p.x, p.z)));
    base.and_then(|b| b.block_entity(p).and_then(|e| parse_snbt_compound(&e.nbt).ok())).map_or(0, |c| bees_of(&c).len())
}

/// `CampfireBlock.isSmokeyPos`
pub fn smokey(g: &TenantInner, dim: Dimension, p: BlockPos) -> bool {
    let Some(w) = g.world_for(dim) else { return false };
    for d in 1..=5 {
        let q = BlockPos::new(p.x, p.y - d, p.z);
        let st = w.get_block(q);
        if tagged(st, "campfires") && get_property(st, "lit") == Some("true") {
            return true;
        }
        // Smoke stops where a block fills the middle.
        let full = collision_boxes_at(st, q).iter().any(|b| b[0] < 0.625 && b[3] > 0.375 && b[2] < 0.625 && b[5] > 0.375 && b[4] - b[1] > 0.0);
        if full {
            let under = w.get_block(rel(q, Dir::Down));
            return tagged(under, "campfires") && get_property(under, "lit") == Some("true");
        }
    }
    false
}

impl TenantRuntime {
    /// `BeehiveBlockEntity.addOccupant`
    fn enter_hive(&self, g: &mut TenantInner, id: i32, dim: Dimension, p: BlockPos) {
        if occupants(g, dim, p) >= 3 {
            return;
        }
        self.know_hive(g, dim, p);
        let Some(v) = g.entity_view(id) else { return };
        let mut nbt = g.entity_nbt(&v, false);
        FORGOTTEN.iter().for_each(|k| {
            nbt.remove(k);
        });
        let mut all = Compound::new();
        all.put("id", Tag::String("minecraft:bee".into()));
        for (k, v) in nbt.0 {
            all.put(k, v);
        }
        let nectar = all.get("HasNectar").and_then(Tag::as_f64).unwrap_or(0.0) != 0.0;
        let flower = g.mobs.iter_mut().find(|m| m.entity_id == id).and_then(mind).and_then(|b| b.flower);
        let coin = g.world_for_mut(dim).rand_int(2) == 0;
        let e = g.block_entity_extra.entry((dim, p)).or_default();
        let mut l = bees_of(e);
        let mut o = Compound::new();
        o.put("entity_data", Tag::Compound(all));
        o.put("ticks_in_hive", Tag::Int(0));
        o.put("min_ticks_in_hive", Tag::Int(if nectar { 2400 } else { 600 }));
        l.push(o);
        e.put("bees", Tag::List(l.into_iter().map(Tag::Compound).collect()));
        if let Some(f) = flower.filter(|_| e.get("flower_pos").is_none() || coin) {
            e.put("flower_pos", Tag::IntArray(vec![f.x, f.y, f.z]));
        }
        g.play_sound(dim, (p.x as f64, p.y as f64, p.z as f64), "block.beehive.enter", 4, 1.0, 1.0, None, self.compression());
        self.stop_riding(g, id);
        self.unleash(g, id, true);
        g.mobs.retain(|m| m.entity_id != id);
        self.hive_changed(g, dim, p);
    }

    /// Generated hives become part of the world once something happens to them.
    fn know_hive(&self, g: &mut TenantInner, dim: Dimension, p: BlockPos) {
        if g.block_entities.contains_key(&(dim, p)) {
            return;
        }
        let base = g.world_for(dim).map(|w| w.base(ChunkPos::from_block(p.x, p.z)));
        let c = base.and_then(|b| b.block_entity(p).and_then(|e| parse_snbt_compound(&e.nbt).ok())).unwrap_or_default();
        self.set_block_entity(g, dim, p, &c);
    }

    /// `setChanged`: with a fire next to it everybody leaves.
    fn hive_changed(&self, g: &mut TenantInner, dim: Dimension, p: BlockPos) {
        g.survival_dirty = true;
        if occupants(g, dim, p) > 0 && fire_near(g, dim, p) {
            self.release_bees(g, dim, p, Release::Emergency, None);
        }
    }

    /// `serverTick`
    pub(crate) fn tick_hive(&self, g: &mut TenantInner, dim: Dimension, p: BlockPos) {
        let Some(Tag::List(l)) = g.block_entity_extra.get_mut(&(dim, p)).and_then(|e| e.get_mut("bees")) else { return };
        if l.is_empty() {
            return;
        }
        let mut due = false;
        for b in l.iter_mut() {
            let Tag::Compound(b) = b else { continue };
            let n = |k: &str| b.get(k).and_then(Tag::as_f64).unwrap_or(0.0) as i32;
            let (t, least) = (n("ticks_in_hive"), n("min_ticks_in_hive"));
            due |= t > least;
            b.put("ticks_in_hive", Tag::Int(t + 1));
        }
        let now = g.meta.world_age;
        if due && g.block_entities.hives.get(&(dim, p)).is_none_or(|t| *t <= now) {
            g.block_entities.hives.remove(&(dim, p));
            if !self.release_due(g, dim, p) {
                // cooldownFailedBeehiveReleases
                g.block_entities.hives.insert((dim, p), now + 300);
            }
        }
        if now % 10 == 0 && fire_near(g, dim, p) {
            self.release_bees(g, dim, p, Release::Emergency, None);
        }
        let w = g.world_for_mut(dim);
        if w.rand_f64() < 0.005 && occupants(g, dim, p) > 0 {
            g.play_sound(dim, (p.x as f64 + 0.5, p.y as f64, p.z as f64 + 0.5), "block.beehive.work", 4, 1.0, 1.0, None, self.compression());
        }
    }

    /// Those whose time has come; false when they could not get out.
    fn release_due(&self, g: &mut TenantInner, dim: Dimension, p: BlockPos) -> bool {
        let Some(e) = g.block_entity_extra.get(&(dim, p)) else { return true };
        let (mut left, mut all_out) = (Vec::new(), true);
        let l = bees_of(e);
        let st = g.world_for_mut(dim).get_block(p);
        for b in l {
            let n = |k: &str| b.get(k).and_then(Tag::as_f64).unwrap_or(0.0) as i32;
            // The counter has moved on already.
            if n("ticks_in_hive") - 1 <= n("min_ticks_in_hive") {
                left.push(b);
                continue;
            }
            let nectar = b.get("entity_data").and_then(Tag::as_compound).and_then(|d| d.get("HasNectar")).and_then(Tag::as_f64).unwrap_or(0.0) != 0.0;
            if self.release_bee(g, dim, p, st, &b, if nectar { Release::HoneyDelivered } else { Release::Released }).is_none() {
                all_out = false;
                left.push(b);
            }
        }
        self.keep_bees(g, dim, p, left);
        all_out
    }

    fn keep_bees(&self, g: &mut TenantInner, dim: Dimension, p: BlockPos, l: Vec<Compound>) {
        g.block_entity_extra.entry((dim, p)).or_default().put("bees", Tag::List(l.into_iter().map(Tag::Compound).collect()));
        self.hive_changed(g, dim, p);
    }

    /// `emptyAllLivingFromHive`
    pub(crate) fn release_bees(&self, g: &mut TenantInner, dim: Dimension, p: BlockPos, how: Release, player: Option<i32>) {
        self.know_hive(g, dim, p);
        let l = g.block_entity_extra.get(&(dim, p)).map(bees_of).unwrap_or_default();
        let st = g.world_for_mut(dim).get_block(p);
        self.release_these(g, dim, p, st, l, how, player);
        g.block_entity_extra.entry((dim, p)).or_default().put("bees", Tag::List(Vec::new()));
        g.survival_dirty = true;
    }

    /// Lets bees out that may no longer have a hive.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn release_these(&self, g: &mut TenantInner, dim: Dimension, p: BlockPos, st: u16, l: Vec<Compound>, how: Release, player: Option<i32>) {
        let calm = smokey(g, dim, p);
        for b in l {
            let Some(id) = self.release_bee(g, dim, p, st, &b, how) else { continue };
            let Some(at) = player.and_then(|e| g.players.get(&e)).map(|p| [p.x, p.y, p.z]) else { continue };
            let uuid = player.and_then(|e| g.players.get(&e)).map(|p| p.uuid).unwrap_or_default();
            let Some(m) = g.mobs.iter_mut().find(|m| m.entity_id == id) else { continue };
            if (m.x - at[0]).powi(2) + (m.y - at[1]).powi(2) + (m.z - at[2]).powi(2) > 16.0 {
                continue;
            }
            if calm {
                super::raids::set_note(m, "CannotEnterHiveTicks", Tag::Int(400));
            } else {
                anger(m, player.unwrap_or(0), uuid);
            }
        }
    }

    /// `releaseOccupant`
    fn release_bee(&self, g: &mut TenantInner, dim: Dimension, p: BlockPos, st: u16, o: &Compound, how: Release) -> Option<i32> {
        let wet = dim.is_overworld() && (crate::tenant::sky_darken_and_angle(g, dim).0 >= 4 || g.raining(dim));
        if wet && how != Release::Emergency {
            return None;
        }
        let d = get_property(st, "facing").and_then(Dir::from_name).unwrap_or(Dir::North);
        let shut = !atomic_data::collision_boxes(g.world_for_mut(dim).get_block(rel(p, d))).is_empty();
        if shut && how != Release::Emergency {
            return None;
        }
        let mut nbt = o.get("entity_data").and_then(Tag::as_compound).cloned().unwrap_or_default();
        FORGOTTEN.iter().chain(&["id"]).for_each(|k| {
            nbt.remove(k);
        });
        let ticks = o.get("ticks_in_hive").and_then(Tag::as_f64).unwrap_or(0.0) as i32;
        nbt.put("hive_pos", Tag::IntArray(vec![p.x, p.y, p.z]));
        nbt.put("NoGravity", Tag::Byte(1));
        let flower = g.block_entity_extra.get(&(dim, p)).and_then(|e| e.get("flower_pos")).cloned();
        if let Some(f) = flower.filter(|_| nbt.get("flower_pos").is_none()) {
            if g.world_for_mut(dim).rand_f32() < 0.9 {
                nbt.put("flower_pos", f);
            }
        }
        if how == Release::HoneyDelivered {
            nbt.put("HasNectar", Tag::Byte(0));
        }
        // setBeeReleaseData
        let age = nbt.get("Age").and_then(Tag::as_f64).unwrap_or(0.0) as i32;
        let age = if age < 0 { (age + ticks).min(0) } else { (age - ticks).max(0) };
        nbt.put("Age", Tag::Int(age));
        let love = nbt.get("InLove").and_then(Tag::as_f64).unwrap_or(0.0) as i32;
        nbt.put("InLove", Tag::Int((love - ticks).max(0)));
        let half = if age < 0 { 0.5 } else { 1.0 };
        let (w, h) = (0.7 * half, 0.6 * half);
        let out = if shut { 0.0 } else { 0.55 + w / 2.0 };
        let (dx, _, dz) = d.offset();
        let at = [p.x as f64 + 0.5 + out * dx as f64, p.y as f64 + 0.5 - h / 2.0, p.z as f64 + 0.5 + out * dz as f64];
        let id = self.load_entity(g, "bee", Uuid::new_v4(), dim, at, &nbt)?;
        if how == Release::HoneyDelivered && tagged(st, "beehives") {
            let level: i32 = get_property(st, "honey_level").and_then(|v| v.parse().ok()).unwrap_or(5);
            if level < 5 {
                let more = if g.world_for_mut(dim).rand_int(100) == 0 { 2 } else { 1 };
                let new = (level + more).min(5);
                let ns = with_property(st, "honey_level", &new.to_string()).unwrap_or(st);
                let interner = self.interner.clone();
                self.set_state(g, dim, &interner, p, ns, 3);
            }
        }
        g.play_sound(dim, (p.x as f64 + 0.5, p.y as f64 + 0.5, p.z as f64 + 0.5), "block.beehive.exit", 4, 1.0, 1.0, None, self.compression());
        Some(id)
    }

    /// `BeehiveBlock.angerNearbyBees`
    pub(crate) fn anger_bees(&self, g: &mut TenantInner, dim: Dimension, p: BlockPos) {
        let b = Aabb {
            min: [p.x as f64 - 8.0, p.y as f64 - 6.0, p.z as f64 - 8.0],
            max: [p.x as f64 + 9.0, p.y as f64 + 7.0, p.z as f64 + 9.0],
        };
        let l: Vec<i32> = g
            .players
            .values()
            .filter(|p| p.dimension == dim && p.gamemode != 3 && crate::vanilla::player_move::bb(p).intersects(&b))
            .map(|p| p.entity_id)
            .collect();
        if l.is_empty() {
            return;
        }
        for i in 0..g.mobs.len() {
            let m = &g.mobs[i];
            let near = m.def().name == "bee" && m.dimension == dim && crate::vanilla::dispenser::mob_box(m).intersects(&b);
            if !near || m.ai.as_ref().is_some_and(|a| a.target.is_some()) {
                continue;
            }
            let who = l[g.world_for_mut(dim).rand_int(l.len() as u32) as usize];
            let uuid = g.players.get(&who).map(|p| p.uuid).unwrap_or_default();
            anger(&mut g.mobs[i], who, uuid);
        }
    }

    /// Honey was taken by hand: whoever is in there comes out, unless a campfire calms them.
    pub(crate) fn honey_taken(&self, g: &mut TenantInner, dim: Dimension, p: BlockPos, st: u16, eid: i32, interner: &SectionInterner) {
        let calm = smokey(g, dim, p);
        if !calm && occupants(g, dim, p) > 0 {
            self.anger_bees(g, dim, p);
        }
        self.set_state(g, dim, interner, p, with_property(st, "honey_level", "0").unwrap_or(st), 3);
        if !calm {
            self.release_bees(g, dim, p, Release::Emergency, Some(eid));
        }
    }
}

/// `setTarget` of a bee
fn anger(m: &mut WorldMob, who: i32, uuid: uuid::Uuid) {
    if let Some(a) = m.ai.as_mut() {
        a.target = Some(who);
    } else {
        let r = m.uuid.as_u128() as u32 ^ m.x.to_bits() as u32;
        super::angry::hold(m, who, uuid, 400 + (r % 381) as i32);
    }
}

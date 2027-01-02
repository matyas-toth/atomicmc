//! Those who come by now and then (`CustomSpawner`): phantoms, patrols, cats, wandering traders and
//! the zombies of a siege; and what wandering traders do while they are here.

use super::birth::{be_born, biome_in, Group, Reason};
use super::goals::{COMBAT, JUMP, LOOK, MOVE};
use super::raids::{note, wear_banner};
use super::special::Special;
use super::spawner::{empty_enough, placement_ok, rules, valid_floor};
use super::{Cx, Rng};
use crate::combat::effect_id;
use crate::mob_ai::WorldMob;
use crate::tenant::{TenantInner, TenantRuntime};
use crate::vanilla::gamerules::rule;
use crate::vanilla::nbt::Tag;
use crate::vanilla::villager::{villager, villager_mut};
use atomic_protocol::items::ItemStack;
use atomic_protocol::types::BlockPos;
use atomic_world::poi::{Occupancy, HOME, MEETING};
use atomic_world::vredstone::{rel, Dir};
use atomic_world::worldgen::data;
use atomic_world::worldgen::level::HeightmapKind;
use atomic_world::{ChunkPos, Dimension};
use uuid::Uuid;

/// When they come next, in ticks.
#[derive(Debug, Clone)]
pub struct Visits {
    phantoms: i32,
    patrol: i32,
    cat: i32,
    /// `tickDelay`, `spawnDelay` and `spawnChance` of the trader.
    trader: (i32, i32, i32),
    /// Whether this night brings a siege, where, how many are left and when the next comes.
    siege: bool,
    siege_at: Option<BlockPos>,
    zombies: i32,
    next_zombie: i32,
}

impl Default for Visits {
    fn default() -> Self {
        Visits { phantoms: 0, patrol: 0, cat: 0, trader: (1200, 24000, 25), siege: false, siege_at: None, zombies: 0, next_zombie: 0 }
    }
}

type Seen = (i32, bool, BlockPos);

/// `NaturalSpawner.isValidEmptySpawnBlock`
fn empty(g: &TenantInner, dim: Dimension, p: BlockPos, kind: u16) -> bool {
    g.world_for(dim).is_some_and(|w| w.is_ready(ChunkPos::from_block(p.x, p.z)) && empty_enough(w.get_block(p), kind))
}

fn known_around(g: &TenantInner, dim: Dimension, p: BlockPos, r: i32) -> bool {
    let Some(w) = g.world_for(dim) else { return false };
    let (a, b) = (ChunkPos::from_block(p.x - r, p.z - r), ChunkPos::from_block(p.x + r, p.z + r));
    (a.x..=b.x).all(|x| (a.z..=b.z).all(|z| w.is_ready(ChunkPos::new(x, z))))
}

impl TenantRuntime {
    /// `ServerLevel.tickCustomSpawners` of the overworld.
    pub(crate) fn tick_visitors(&self, g: &mut TenantInner, dim: Dimension) {
        let block = |p: &crate::tenant::ConnectedPlayer| BlockPos::new(p.x.floor() as i32, p.y.floor() as i32, p.z.floor() as i32);
        let players: Vec<Seen> = g.players.values().filter(|p| p.dimension == dim).map(|p| (p.entity_id, p.gamemode == 3, block(p))).collect();
        if players.is_empty() || !g.rules(dim).get_bool(rule::DO_MOB_SPAWNING) {
            return;
        }
        let mut r = Rng(g.world_for_mut(dim).rand_u64());
        let mut v = std::mem::take(g.visits_mut(dim));
        let enemies = g.monsters_spawn(dim) && g.difficulty(dim) > 0;
        let dark = crate::tenant::sky_darken_and_angle(g, dim).0;
        if enemies {
            self.phantoms(g, dim, &mut v, &players, dark, &mut r);
            self.patrol(g, dim, &mut v, &players, dark, &mut r);
        }
        if g.animals_spawn(dim) {
            self.cat(g, dim, &mut v, &players, &mut r);
        }
        if dark >= 4 && enemies {
            self.siege(g, dim, &mut v, &players, &mut r);
        } else {
            v.siege = false;
            v.siege_at = None;
        }
        self.trader(g, dim, &mut v, &players, &mut r);
        *g.visits_mut(dim) = v;
    }

    /// One of a kind, born and in the world.
    fn arrives(&self, g: &mut TenantInner, dim: Dimension, kind: &str, at: [f64; 3], yaw: f32, why: Reason, group: &mut Group, r: &mut Rng, f: impl FnOnce(&mut WorldMob)) -> Option<i32> {
        let t = atomic_data::entity_id_by_name(kind)?;
        if !self.may_spawn(g, kind, dim, at, atomic_plugin_api::SpawnCause::Natural) {
            return None;
        }
        let mut m = WorldMob::new(self.alloc_entity_id(), Uuid::new_v4(), t, dim, at[0], at[1], at[2]);
        m.yaw = yaw;
        let b = g.birth_at(dim, at, why);
        be_born(&mut m, &b, group, r);
        f(&mut m);
        Some(self.add_mob(g, m))
    }

    /// `PhantomSpawner`
    fn phantoms(&self, g: &mut TenantInner, dim: Dimension, v: &mut Visits, players: &[Seen], dark: i32, r: &mut Rng) {
        if !g.rules(dim).get_bool(rule::DO_INSOMNIA) {
            return;
        }
        v.phantoms -= 1;
        if v.phantoms > 0 {
            return;
        }
        // Paper: 60 to 119 seconds
        v.phantoms += (60 + r.int(60)) * 20;
        if dark < 5 {
            return;
        }
        let Some(kind) = atomic_data::entity_id_by_name("phantom") else { return };
        for (eid, spectator, at) in players {
            let creative = g.players.get(eid).is_some_and(|p| p.gamemode == 1);
            let sky = g.world_for(dim).is_some_and(|w| w.light_at(*at).0 >= 15);
            if *spectator || creative || at.y < 63 || !sky {
                continue;
            }
            let b = g.birth_at(dim, [at.x as f64, at.y as f64, at.z as f64], Reason::Natural);
            if b.effective <= r.f32() * 3.0 {
                continue;
            }
            let awake = g.players[eid].adv.stats.custom("time_since_rest").max(1);
            if r.int(awake) < 72000 {
                continue;
            }
            let p = BlockPos::new(at.x - 10 + r.int(21), at.y + 20 + r.int(15), at.z - 10 + r.int(21));
            if empty(g, dim, p, kind) {
                let mut group = Group::default();
                for _ in 0..1 + r.int(g.difficulty(dim) as i32 + 1) {
                    self.arrives(g, dim, "phantom", [p.x as f64 + 0.5, p.y as f64, p.z as f64 + 0.5], 0.0, Reason::Natural, &mut group, r, |_| {});
                }
            }
        }
    }

    /// `PatrolSpawner`
    fn patrol(&self, g: &mut TenantInner, dim: Dimension, v: &mut Visits, players: &[Seen], dark: i32, r: &mut Rng) {
        if !g.rules(dim).get_bool(rule::DO_PATROL_SPAWNING) {
            return;
        }
        let (_, spectator, at) = players[r.int(players.len() as i32) as usize];
        if spectator {
            return;
        }
        v.patrol -= 1;
        if v.patrol > 0 {
            return;
        }
        v.patrol += 12000 + r.int(1200);
        if g.day_time(dim) / 24000 < 5 || dark >= 4 || r.f64() >= 0.2 || self.near_village(g, dim, at, 2) {
            return;
        }
        let far = |r: &mut Rng| (24 + r.int(24)) * if r.bool() { -1 } else { 1 };
        let mut p = BlockPos::new(at.x + far(r), at.y, at.z + far(r));
        if !known_around(g, dim, p, 10) || g.world_for(dim).is_none_or(|w| biome_in(w.biome(p), "without_patrol_spawns")) {
            return;
        }
        let b = g.birth_at(dim, [p.x as f64, p.y as f64, p.z as f64], Reason::Patrol);
        for k in 0..b.effective.ceil() as i32 + 1 {
            if !known_around(g, dim, p, 0) {
                break;
            }
            p.y = g.world_for(dim).map_or(0, |w| w.height(HeightmapKind::MotionBlockingNoLeaves, p.x, p.z));
            if !self.patrol_member(g, dim, p, k == 0, r) && k == 0 {
                break;
            }
            p.x += r.int(5) - r.int(5);
            p.z += r.int(5) - r.int(5);
        }
    }

    fn patrol_member(&self, g: &mut TenantInner, dim: Dimension, p: BlockPos, leads: bool, r: &mut Rng) -> bool {
        let Some(kind) = atomic_data::entity_id_by_name("pillager") else { return false };
        // checkPatrollingMonsterSpawnRules
        let fits = g.world_for(dim).is_some_and(|w| w.light_at(p).1 <= 8 && valid_floor(w.get_block(rel(p, Dir::Down)), kind));
        if !fits || !empty(g, dim, p, kind) {
            return false;
        }
        let at = [p.x as f64, p.y as f64, p.z as f64];
        let born = self.arrives(g, dim, "pillager", at, 0.0, Reason::Patrol, &mut Group::default(), r, |m| {
            if leads {
                super::raids::set_note(m, "PatrolLeader", Tag::Byte(1));
                wear_banner(m);
                super::illagers::find_target(m);
            }
        });
        born.is_some()
    }

    fn near_village(&self, g: &mut TenantInner, dim: Dimension, p: BlockPos, sections: i32) -> bool {
        self.know_pois(g, dim, p, sections * 16 + 16);
        g.world_for(dim).is_some_and(|w| w.sections_to_village(p) <= sections)
    }

    /// `CatSpawner`
    fn cat(&self, g: &mut TenantInner, dim: Dimension, v: &mut Visits, players: &[Seen], r: &mut Rng) {
        v.cat -= 1;
        if v.cat > 0 {
            return;
        }
        v.cat = 1200;
        let at = players[r.int(players.len() as i32) as usize].2;
        let far = |r: &mut Rng| (8 + r.int(24)) * if r.bool() { -1 } else { 1 };
        let p = BlockPos::new(at.x + far(r), at.y, at.z + far(r));
        let Some(kind) = atomic_data::entity_id_by_name("cat") else { return };
        if !known_around(g, dim, p, 10) || !g.world_for(dim).is_some_and(|w| placement_ok(w, kind, p)) {
            return;
        }
        let cats = |g: &TenantInner, d: f64| {
            let near = |m: &&WorldMob| {
                m.entity_type_id == kind
                    && m.dimension == dim
                    && (m.x - p.x as f64 - 0.5).abs() < d + 0.8
                    && (m.y - p.y as f64).abs() < 8.8
                    && (m.z - p.z as f64 - 0.5).abs() < d + 0.8
            };
            g.mobs.iter().filter(near).count()
        };
        let hut = if self.near_village(g, dim, p, 2) {
            self.know_pois(g, dim, p, 48);
            let beds = g.world_for(dim).map_or(0, |w| w.pois_near(p, 48, Occupancy::Any, |k| k == HOME).iter().filter(|b| b.used > 0).count());
            if beds <= 4 || cats(g, 48.0) >= 5 {
                return;
            }
            false
        } else {
            let inside = g.world_for(dim).and_then(|w| w.source.generator_at(ChunkPos::from_block(p.x, p.z))).is_some_and(|s| {
                let l = data::tag_entries("worldgen/structure", "cats_spawn_in");
                s.references(p.x >> 4, p.z >> 4).iter().any(|(d, starts)| {
                    l.contains(&d.name) && starts.iter().any(|s| s.pieces.iter().any(|x| x.bb.contains(p)))
                })
            });
            if !inside || cats(g, 16.0) > 0 {
                return;
            }
            true
        };
        let at = [p.x as f64 + 0.5, p.y as f64, p.z as f64 + 0.5];
        self.arrives(g, dim, "cat", at, 0.0, Reason::Natural, &mut Group::default(), r, |m| {
            if hut {
                m.ext_mut().persistence_required = true;
            }
        });
    }

    /// `VillageSiege`
    fn siege(&self, g: &mut TenantInner, dim: Dimension, v: &mut Visits, players: &[Seen], r: &mut Rng) {
        if g.day_time(dim).rem_euclid(24000) == 18000 {
            v.siege = r.int(10) == 0;
        }
        if !v.siege {
            return;
        }
        if v.siege_at.is_none() {
            let Some(at) = players.iter().filter(|p| !p.1).map(|p| p.2).find(|p| {
                self.is_village(g, dim, *p) && !g.world_for(dim).is_some_and(|w| biome_in(w.biome(*p), "without_zombie_sieges"))
            }) else {
                return;
            };
            v.siege_at = Some(at);
            for _ in 0..10 {
                let a = r.f32() * std::f32::consts::TAU;
                let q = BlockPos::new(at.x + (super::cos(a) * 32.0).floor() as i32, at.y, at.z + (super::sin(a) * 32.0).floor() as i32);
                if self.siege_place(g, dim, q, r).is_some() {
                    v.siege_at = Some(q);
                    (v.next_zombie, v.zombies) = (0, 20);
                    break;
                }
            }
        }
        if v.next_zombie > 0 {
            v.next_zombie -= 1;
            return;
        }
        v.next_zombie = 2;
        if v.zombies <= 0 {
            v.siege = false;
            return;
        }
        v.zombies -= 1;
        if let Some(p) = v.siege_at.and_then(|q| self.siege_place(g, dim, q, r)) {
            let yaw = r.f32() * 360.0;
            self.arrives(g, dim, "zombie", [p.x as f64 + 0.5, p.y as f64, p.z as f64 + 0.5], yaw, Reason::Event, &mut Group::default(), r, |_| {});
        }
    }

    fn siege_place(&self, g: &mut TenantInner, dim: Dimension, at: BlockPos, r: &mut Rng) -> Option<BlockPos> {
        let kind = atomic_data::entity_id_by_name("zombie")?;
        for _ in 0..10 {
            let (x, z) = (at.x + r.int(16) - 8, at.z + r.int(16) - 8);
            if !known_around(g, dim, BlockPos::new(x, at.y, z), 0) {
                continue;
            }
            let p = BlockPos::new(x, g.world_for(dim)?.height(HeightmapKind::WorldSurface, x, z), z);
            let light = self.light(g, dim);
            if self.is_village(g, dim, p) && rules(g.world_for(dim)?, kind, p, &light, true, r) {
                return Some(p);
            }
        }
        None
    }

    /// `WanderingTraderSpawner`
    fn trader(&self, g: &mut TenantInner, dim: Dimension, v: &mut Visits, players: &[Seen], r: &mut Rng) {
        if !g.rules(dim).get_bool(rule::DO_TRADER_SPAWNING) {
            return;
        }
        let t = &mut v.trader;
        if t.0 > 1 {
            t.0 -= 1;
            return;
        }
        t.0 = 1200;
        t.1 -= 1200;
        if t.1 > 0 {
            return;
        }
        t.1 = 24000;
        let chance = t.2;
        t.2 = (t.2 + 25).clamp(25, 75);
        if r.int(100) <= chance && self.bring_trader(g, dim, players, r) {
            v.trader.2 = 25;
        }
    }

    fn bring_trader(&self, g: &mut TenantInner, dim: Dimension, players: &[Seen], r: &mut Rng) -> bool {
        let at = players[r.int(players.len() as i32) as usize].2;
        if r.int(10) != 0 {
            return false;
        }
        self.know_pois(g, dim, at, 48);
        let bell = g.world_for(dim).and_then(|w| w.pois_near(at, 48, Occupancy::Any, |k| k == MEETING).first().map(|p| p.pos));
        let to = bell.unwrap_or(at);
        let Some(p) = self.trader_place(g, dim, to, 48, r) else { return false };
        let room = (0..=1).all(|x| (0..=2).all(|y| (0..=1).all(|z| {
            let q = BlockPos::new(p.x + x, p.y + y, p.z + z);
            g.world_for(dim).is_some_and(|w| atomic_data::collision_boxes(w.get_block(q)).is_empty())
        })));
        if !room || g.world_for(dim).is_some_and(|w| biome_in(w.biome(p), "without_wandering_trader_spawns")) {
            return false;
        }
        let place = |p: BlockPos| [p.x as f64 + 0.5, p.y as f64, p.z as f64 + 0.5];
        let yaw = r.f32() * 360.0;
        let Some(id) = self.arrives(g, dim, "wandering_trader", place(p), yaw, Reason::Event, &mut Group::default(), r, |m| {
            m.keep_mut().life = 48000;
            super::raids::set_note(m, "wander_target", Tag::IntArray(vec![to.x, to.y, to.z]));
            m.home = Some((to, 16));
        }) else {
            return false;
        };
        for _ in 0..2 {
            let Some(q) = self.trader_place(g, dim, p, 4, r) else { continue };
            let yaw = r.f32() * 360.0;
            let llama = self.arrives(g, dim, "trader_llama", place(q), yaw, Reason::Event, &mut Group::default(), r, |m| {
                m.keep_mut().life = 47999;
                m.age = 0;
                m.is_baby = false;
            });
            if let Some(l) = llama {
                self.leash(g, l, id);
            }
        }
        g.survival_dirty = true;
        true
    }

    /// `findSpawnPositionNear`
    fn trader_place(&self, g: &TenantInner, dim: Dimension, at: BlockPos, d: i32, r: &mut Rng) -> Option<BlockPos> {
        let kind = atomic_data::entity_id_by_name("wandering_trader")?;
        let w = g.world_for(dim)?;
        (0..10).find_map(|_| {
            let (x, z) = (at.x + r.int(d * 2) - d, at.z + r.int(d * 2) - d);
            if !w.is_ready(ChunkPos::from_block(x, z)) {
                return None;
            }
            let p = BlockPos::new(x, w.height(HeightmapKind::WorldSurface, x, z), z);
            placement_ok(w, kind, p).then_some(p)
        })
    }
}

/// Goals of wandering traders.
#[derive(Debug, Clone, Copy)]
pub enum Trading {
    /// `UseItemGoal`: a potion when it gets dark, milk in the morning.
    Drink { milk: bool },
    /// `TradeWithPlayerGoal`
    Stay,
    /// `LookAtTradingPlayerGoal`
    Look { time: i32 },
    /// `WanderToPositionGoal`
    Wander,
    /// `TraderLlamaDefendWanderingTraderGoal`
    Defend { at: u64 },
}

pub fn traits(g: &Trading) -> (u8, bool) {
    match g {
        Trading::Drink { .. } => (0, false),
        Trading::Stay => (JUMP | MOVE, false),
        Trading::Look { .. } => (LOOK, false),
        Trading::Wander => (MOVE, false),
        Trading::Defend { .. } => (super::goals::TARGET, false),
    }
}

fn target_place(c: &Cx) -> Option<BlockPos> {
    match c.m().keep.as_ref()?.nbt.as_ref()?.get("wander_target")? {
        Tag::IntArray(a) if a.len() == 3 => Some(BlockPos::new(a[0], a[1], a[2])),
        _ => None,
    }
}

fn too_far(c: &Cx, p: BlockPos, d: f64) -> bool {
    c.dist2([p.x as f64 + 0.5, p.y as f64 + 0.5, p.z as f64 + 0.5]) >= d * d
}

/// `isInvisible`, which follows the effect with the next tick; so they often drink twice.
fn invisible(c: &Cx) -> bool {
    matches!(c.ai().special, Special::Trader { hidden: true })
}

fn led_by_attacked(c: &Cx) -> Option<(i32, u64)> {
    let h = c.g.holder_of(c.id)?;
    let i = super::index_of(c.g, h)?;
    let t = &c.g.mobs[i];
    t.last_hurt_by.filter(|_| t.def().name == "wandering_trader")
}

pub fn can_use(c: &mut Cx, g: &mut Trading) -> bool {
    match g {
        Trading::Drink { milk: false } => c.dim.is_overworld() && !c.bright_outside() && !invisible(c),
        Trading::Drink { milk: true } => c.bright_outside() && invisible(c),
        Trading::Stay => c.ai().on_ground && super::villagers::customer(c).is_some(),
        Trading::Look { .. } => villager(c.m()).is_some_and(|v| v.customer.is_some()),
        Trading::Wander => target_place(c).is_some_and(|p| too_far(c, p, 2.0)),
        Trading::Defend { at } => {
            let Some((who, when)) = led_by_attacked(c) else { return false };
            when != *at && c.ent(who).is_some_and(|e| c.test(COMBAT, &e))
        }
    }
}

pub fn continues(c: &mut Cx, g: &mut Trading) -> bool {
    match g {
        Trading::Drink { .. } => c.ai().using > 0,
        Trading::Look { time } => {
            let e = villager(c.m()).and_then(|v| v.customer).and_then(|e| c.ent(e));
            e.is_some_and(|e| e.alive && c.dist2_to(&e) <= 64.0) && *time > 0
        }
        Trading::Defend { .. } => {
            let r = c.follow_range();
            c.target().is_some_and(|t| t.alive && c.dist2_to(&t) <= r * r)
        }
        _ => can_use(c, g),
    }
}

pub fn start(c: &mut Cx, g: &mut Trading) {
    match g {
        Trading::Drink { milk } => {
            let mut s = ItemStack::new(atomic_data::item_id_by_name(if *milk { "milk_bucket" } else { "potion" }).unwrap_or(0) as i32, 1);
            if !*milk {
                s.set_potion(atomic_data::POTIONS.iter().position(|p| p.name == "invisibility").map(|p| p as u8));
            }
            c.mm().equipment_mut()[0] = s;
            c.aim().using = 1;
        }
        Trading::Stay => c.aim().nav.stop(),
        Trading::Look { time } => *time = super::goals::half(40 + c.rng().int(40)),
        Trading::Wander => {}
        Trading::Defend { at } => {
            if let Some((who, when)) = led_by_attacked(c) {
                *at = when;
                c.set_target(Some(who));
            }
        }
    }
}

pub fn stop(c: &mut Cx, g: &mut Trading) {
    match g {
        Trading::Drink { milk } => {
            c.mm().equipment_mut()[0] = ItemStack::EMPTY;
            let pitch = c.rng().f32() * 0.2 + 0.9;
            c.sound(if *milk { "entity.wandering_trader.reappeared" } else { "entity.wandering_trader.disappeared" }, 1.0, pitch);
        }
        Trading::Stay => {
            if let Some(v) = villager_mut(c.mm()) {
                v.customer = None;
            }
        }
        Trading::Wander => {
            super::raids::forget(c.mm(), "wander_target");
            c.aim().nav.stop();
        }
        Trading::Defend { .. } => c.set_target(None),
        Trading::Look { .. } => {}
    }
}

pub fn tick(c: &mut Cx, g: &mut Trading) {
    match g {
        Trading::Look { time } => {
            *time -= 1;
            if let Some(e) = villager(c.m()).and_then(|v| v.customer).and_then(|e| c.ent(e)) {
                let n = c.name();
                c.look_at_ent(&e, super::control::head_speed(n), super::control::max_head_pitch(n));
            }
        }
        Trading::Wander => {
            let Some(t) = target_place(c).filter(|_| c.ai().nav.done()) else { return };
            let p = c.pos();
            let mut to = [t.x as f64, t.y as f64, t.z as f64];
            if too_far(c, t, 10.0) {
                let d = [to[0] - p[0], to[1] - p[1], to[2] - p[2]];
                let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt().max(1.0e-5);
                to = [0, 1, 2].map(|k| p[k] + d[k] / len * 10.0);
            }
            c.go_to(to, 0.35);
        }
        _ => {}
    }
}

/// What a trader drinks takes 32 ticks.
pub fn step(c: &mut Cx) {
    let hidden = c.m().ext.as_ref().is_some_and(|e| e.effects.has(effect_id::INVISIBILITY));
    c.aim().special = Special::Trader { hidden };
    let n = c.ai().using;
    if n == 0 {
        return;
    }
    let milk = c.holding("milk_bucket");
    // It has been at it for n - 1 ticks.
    let left = 33 - n as i32;
    let sound = if milk { "entity.wandering_trader.drink_milk" } else { "entity.wandering_trader.drink_potion" };
    if n > 8 && left % 4 == 0 {
        let pitch = 0.9 + c.rng().f32() * 0.1;
        c.sound(sound, 0.5, pitch);
    }
    if left > 1 {
        c.aim().using += 1;
        return;
    }
    c.aim().using = 0;
    let id = c.id;
    if milk {
        c.rt.clear_mob_effects(c.g, id);
    } else {
        c.rt.add_effect(c.g, id, effect_id::INVISIBILITY, 0, 3600);
    }
}

/// Whether a patrolling or raiding mob may be forgotten when it is this far away.
pub fn stays(m: &WorldMob, d2: f64) -> bool {
    note(m, "RaidId").is_some() || note(m, "Patrolling").unwrap_or(0) != 0 && d2 <= 16384.0
}

//! The weather cycle, what rain and frost do to blocks, and lightning.

use super::advancements::about;
use super::gamerules::rule;
use super::nbt::Compound;
use crate::tenant::{TenantInner, TenantRuntime};
use atomic_protocol::items::ItemStack;
use atomic_protocol::packets::*;
use atomic_protocol::types::BlockPos;
use atomic_world::physics::Aabb;
use atomic_world::section::SectionInterner;
use atomic_world::worldgen::biome;
use atomic_world::worldgen::level::HeightmapKind;
use atomic_world::{behavior, blocks, ChunkPos, Dimension};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// `ServerLevelData` of the weather, and how far it has come on.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct Weather {
    pub clear_time: i32,
    pub rain_time: i32,
    pub thunder_time: i32,
    /// What it is going to be; the levels follow within seconds.
    pub rain: bool,
    pub thunder: bool,
    pub rain_level: f32,
    pub thunder_level: f32,
}

/// `ServerLevel.RAIN_DELAY` and the like.
pub const RAIN_DELAY: (i32, i32) = (12000, 180_000);
pub const RAIN_DURATION: (i32, i32) = (12000, 24000);
pub const THUNDER_DELAY: (i32, i32) = (12000, 180_000);
pub const THUNDER_DURATION: (i32, i32) = (3600, 15600);

const SEA_LEVEL: i32 = 63;

fn name(st: u16) -> &'static str {
    atomic_data::block_def_for_state(st).name
}

fn state(n: &str) -> u16 {
    atomic_data::default_state_by_name(n).unwrap_or(0)
}

fn prop(st: u16, k: &str) -> Option<&'static str> {
    atomic_data::block_state::get_property(st, k)
}

fn with(st: u16, k: &str, v: &str) -> u16 {
    atomic_data::block_state::with_property(st, k, v).unwrap_or(st)
}

/// `DifficultyInstance.getEffectiveDifficulty` of a chunk nobody has lived in yet.
fn effective_difficulty(g: &TenantInner) -> f32 {
    const MOON: [f32; 8] = [1.0, 0.75, 0.5, 0.25, 0.0, 0.25, 0.5, 0.75];
    let d = g.settings.difficulty;
    let day = g.meta.time_of_day;
    let grown = ((day as f32 - 72000.0) / 1_440_000.0).clamp(0.0, 1.0) * 0.25;
    let moon = (MOON[(day / 24000).rem_euclid(8) as usize] * 0.25).clamp(0.0, grown);
    d as f32 * (0.75 + grown + if d == 1 { moon * 0.5 } else { moon })
}

impl Weather {
    pub fn raining(&self) -> bool {
        self.rain_level > 0.2
    }

    pub fn thundering(&self) -> bool {
        self.thunder_level as f64 * self.rain_level as f64 > 0.9
    }

    /// `setWeatherParameters`
    pub fn set(&mut self, clear: i32, time: i32, rain: bool, thunder: bool) {
        (self.clear_time, self.rain_time, self.thunder_time) = (clear, time, time);
        (self.rain, self.thunder) = (rain, thunder);
    }

    /// `prepareWeather`: a world that wakes up in the rain does not wait for it.
    pub fn prepare(&mut self) {
        if self.rain {
            self.rain_level = 1.0;
            if self.thunder {
                self.thunder_level = 1.0;
            }
        }
    }
}

impl TenantInner {
    pub fn sample(&mut self, range: (i32, i32)) -> i32 {
        range.0 + self.world.rand_int((range.1 - range.0 + 1) as u32) as i32
    }
}

impl TenantRuntime {
    /// `ServerLevel.advanceWeatherCycle`
    pub(crate) fn tick_weather(&self, g: &mut TenantInner) {
        let mut w = g.state.weather;
        let (was, old) = (w.raining(), (w.rain_level, w.thunder_level));
        if g.gamerules.get_bool(rule::DO_WEATHER_CYCLE) {
            if w.clear_time > 0 {
                w.clear_time -= 1;
                (w.thunder_time, w.rain_time) = (!w.thunder as i32, !w.rain as i32);
                (w.thunder, w.rain) = (false, false);
            } else {
                let mut step = |time: &mut i32, on: &mut bool, lasts: (i32, i32), waits: (i32, i32)| {
                    if *time > 0 {
                        *time -= 1;
                        *on ^= *time == 0;
                    } else {
                        *time = g.sample(if *on { lasts } else { waits });
                    }
                };
                step(&mut w.thunder_time, &mut w.thunder, THUNDER_DURATION, THUNDER_DELAY);
                step(&mut w.rain_time, &mut w.rain, RAIN_DURATION, RAIN_DELAY);
            }
        }
        let go = |v: f32, on: bool| (if on { v + 0.01 } else { v - 0.01 }).clamp(0.0, 1.0);
        (w.thunder_level, w.rain_level) = (go(w.thunder_level, w.thunder), go(w.rain_level, w.rain));
        g.state.weather = w;
        (g.raining, g.thundering) = (w.raining(), w.thundering());
        let comp = self.compression();
        let mut out = Vec::new();
        if was != w.raining() {
            out.push(encode_game_event(if was { 1 } else { 2 }, 0.0, comp));
        }
        if old.0 != w.rain_level {
            out.push(encode_game_event(7, w.rain_level, comp));
        }
        if old.1 != w.thunder_level {
            out.push(encode_game_event(8, w.thunder_level, comp));
        }
        for p in g.players.values().filter(|p| p.dimension == Dimension::Overworld) {
            out.iter().for_each(|b| {
                let _ = p.tx.try_send(b.clone());
            });
        }
    }

    /// `resetWeatherCycle` after a night's sleep.
    pub(crate) fn clear_weather(&self, g: &mut TenantInner) {
        let w = &mut g.state.weather;
        (w.rain, w.thunder, w.rain_time, w.thunder_time) = (false, false, 0, 0);
    }

    /// The part of `ServerLevel.tickChunk` that is not random ticks, and `tickThunder`.
    pub(crate) fn tick_sky(&self, g: &mut TenantInner, interner: &SectionInterner) {
        let speed = g.gamerules.get_int(rule::RANDOM_TICK_SPEED).max(0);
        let mut chunks: Vec<ChunkPos> = g.players.values().filter(|p| p.dimension == Dimension::Overworld).flat_map(|p| p.loaded_chunks.iter().copied()).collect();
        if g.players.len() > 1 {
            chunks.sort_unstable_by_key(|c| (c.x, c.z));
            chunks.dedup();
        }
        for c in chunks {
            let w = &mut g.world;
            if g.thundering && w.rand_int(100_000) == 0 {
                self.strike_somewhere(g, c, interner);
            }
            // One in 48 tries: how many miss before the next one that does not.
            let mut left = speed as f64;
            loop {
                let w = &mut g.world;
                left -= 1.0 + ((1.0 - w.rand_f64()).ln() * -47.498_2).floor();
                if left < 0.0 {
                    break;
                }
                let r = w.rand_int(256) as i32;
                let (x, z) = (c.x * 16 + (r & 15), c.z * 16 + (r >> 4));
                if w.is_ready(c) {
                    self.tick_precipitation(g, x, z, interner);
                }
            }
        }
    }

    /// `ServerLevel.tickPrecipitation`
    pub(crate) fn tick_precipitation(&self, g: &mut TenantInner, x: i32, z: i32, interner: &SectionInterner) {
        let dim = Dimension::Overworld;
        let w = &g.world;
        let top = BlockPos::new(x, w.height(HeightmapKind::MotionBlocking, x, z), z);
        let below = BlockPos::new(x, top.y - 1, z);
        let b = w.biome(top);
        let cold = |p: BlockPos| !biome::warm_enough_to_rain(b, p, SEA_LEVEL);
        if cold(below) && w.light_at(below).1 < 10 && name(w.get_block(below)) == "water" && prop(w.get_block(below), "level") == Some("0") {
            let water = |dx: i32, dz: i32| blocks::is_water_or_waterlogged(w.get_block(BlockPos::new(x + dx, below.y, z + dz)));
            if !(water(-1, 0) && water(1, 0) && water(0, -1) && water(0, 1)) {
                self.set_state(g, dim, interner, below, state("ice"), 3);
            }
        }
        if !g.raining || !biome::info(b).has_precipitation {
            return;
        }
        let height = g.gamerules.get_int(rule::SNOW_ACCUMULATION_HEIGHT);
        let w = &g.world;
        if height > 0 && cold(top) && top.y <= dim.max_y() && w.light_at(top).1 < 10 {
            let (here, snow) = (w.get_block(top), state("snow"));
            if name(here) == "snow" {
                let n: i32 = prop(here, "layers").and_then(|v| v.parse().ok()).unwrap_or(1);
                if n < height.min(8) {
                    self.set_state(g, dim, interner, top, with(here, "layers", &(n + 1).to_string()), 3);
                }
            } else if blocks::is_air(here) && behavior::can_survive(w, top, snow) {
                self.set_state(g, dim, interner, top, snow, 3);
            }
        }
        // Cauldrons: AbstractCauldronBlock.handlePrecipitation
        let snows = cold(below);
        let st = g.world.get_block(below);
        let into = if snows { "powder_snow_cauldron" } else { "water_cauldron" };
        let chance = if snows { 0.1 } else { 0.05 };
        let n = name(st);
        if (n == "cauldron" || n == into && prop(st, "level") != Some("3")) && g.world.rand_f32() < chance {
            let new = match prop(st, "level").and_then(|v| v.parse::<i32>().ok()) {
                Some(l) => with(st, "level", &(l + 1).to_string()),
                None => state(into),
            };
            self.set_state(g, dim, interner, below, new, 3);
        }
    }

    /// `ServerLevel.tickThunder` once its chance came up.
    fn strike_somewhere(&self, g: &mut TenantInner, c: ChunkPos, interner: &SectionInterner) {
        let r = g.world.rand_int(256) as i32;
        let at = self.lightning_target(g, c.x * 16 + (r & 15), c.z * 16 + (r >> 4));
        if !behavior::raining_at(&g.world, at) {
            return;
        }
        let effective = effective_difficulty(g);
        let rod = name(g.world.get_block(BlockPos::new(at.x, at.y - 1, at.z))) == "lightning_rod";
        let trap = g.gamerules.get_bool(rule::DO_MOB_SPAWNING) && g.world.rand_f64() < effective as f64 * 0.01 && !rod;
        if trap {
            if let Ok(n) = super::nbt::parse_snbt_compound("{SkeletonTrap:1b}") {
                self.summon_entity(g, Dimension::Overworld, "skeleton_horse", (at.x as f64, at.y as f64, at.z as f64), &n);
            }
        }
        self.strike(g, Dimension::Overworld, [at.x as f64 + 0.5, at.y as f64, at.z as f64 + 0.5], trap, None);
        let _ = interner;
    }

    /// `ServerLevel.findLightningTargetAround`
    fn lightning_target(&self, g: &mut TenantInner, x: i32, z: i32) -> BlockPos {
        let w = &g.world;
        let top = BlockPos::new(x, w.height(HeightmapKind::MotionBlocking, x, z), z);
        // Rods are always put there by somebody.
        let min_y = w.dimension.min_y();
        let mut rod: Option<(i64, BlockPos)> = None;
        for (c, o) in &w.chunks {
            if ((c.x * 16 + 8 - x).abs()).max((c.z * 16 + 8 - z).abs()) > 136 {
                continue;
            }
            let deltas = match o {
                atomic_world::overlay::ChunkOverlay::Sparse(m) => m,
                atomic_world::overlay::ChunkOverlay::Materialized { deltas, .. } => deltas,
            };
            for (k, _) in deltas.iter().filter(|(_, st)| name(**st) == "lightning_rod") {
                let (lx, y, lz) = atomic_world::overlay::unpack_local_pos(*k, min_y);
                let p = BlockPos::new(c.x * 16 + lx as i32, y, c.z * 16 + lz as i32);
                let d = [(p.x - x) as i64, (p.y - top.y) as i64, (p.z - z) as i64].iter().map(|v| v * v).sum::<i64>();
                if d <= 128 * 128 && rod.is_none_or(|r| d < r.0) && w.height(HeightmapKind::WorldSurface, p.x, p.z) - 1 == p.y {
                    rod = Some((d, p));
                }
            }
        }
        if let Some((_, p)) = rod {
            return BlockPos::new(p.x, p.y + 1, p.z);
        }
        let b = Aabb {
            min: [x as f64 - 3.0, top.y as f64 - 3.0, z as f64 - 3.0],
            max: [x as f64 + 4.0, w.dimension.max_y() as f64 + 5.0, z as f64 + 4.0],
        };
        let mut l = self.living_in(g, Dimension::Overworld, &b);
        l.retain(|e| {
            g.entity_view(*e).is_some_and(|v| {
                let p = BlockPos::new(v.pos.0.floor() as i32, v.pos.1.floor() as i32, v.pos.2.floor() as i32);
                g.world.light_at(p).0 >= 15
            })
        });
        if !l.is_empty() {
            let id = l[g.world.rand_int(l.len() as u32) as usize];
            if let Some(v) = g.entity_view(id) {
                return BlockPos::new(v.pos.0.floor() as i32, v.pos.1.floor() as i32, v.pos.2.floor() as i32);
            }
        }
        if top.y == min_y { BlockPos::new(x, top.y + 2, z) } else { top }
    }

    /// Lightning, `only_seen` when it does no harm; `by` whoever called for it.
    pub(crate) fn strike(&self, g: &mut TenantInner, dim: Dimension, at: [f64; 3], only_seen: bool, by: Option<i32>) {
        let id = self.load_entity(g, "lightning_bolt", uuid::Uuid::new_v4(), dim, at, &Compound::new());
        if let Some(e) = g.generic_entities.iter_mut().rev().find(|e| Some(e.entity_id) == id) {
            e.state[2] = only_seen as i32;
            e.state[3] = by.unwrap_or(-1);
        }
    }

    /// `LightningBolt.tick`; false once it is gone. State: life, flashes, whether it is only
    /// seen, who called for it, fires it lit.
    pub(crate) fn tick_lightning(&self, g: &mut TenantInner, i: usize, interner: &SectionInterner) -> bool {
        if g.generic_entities[i].age == 0 {
            let n = g.world.rand_int(3) as i32 + 1;
            (g.generic_entities[i].state[0], g.generic_entities[i].state[1]) = (2, n);
        }
        let e = &mut g.generic_entities[i];
        e.age += 1;
        let (id, dim, at) = (e.entity_id, e.dimension, [e.x, e.y, e.z]);
        let only_seen = e.state[2] != 0;
        let here = BlockPos::new(at[0].floor() as i32, at[1].floor() as i32, at[2].floor() as i32);
        if e.state[0] == 2 {
            if g.settings.difficulty >= 2 {
                self.lightning_fire(g, id, dim, here, 4, only_seen, interner);
            }
            let struck = BlockPos::new(here.x, (at[1] - 1.0e-6).floor() as i32, here.z);
            self.strike_block(g, dim, struck, interner);
            g.game_event(dim, atomic_world::sculk::Event::LightningStrike, at, id, 0);
        }
        let find = |g: &TenantInner| g.generic_entities.iter().position(|e| e.entity_id == id);
        let Some(i) = find(g) else { return true };
        let life = &mut g.generic_entities[i].state[0];
        *life -= 1;
        if *life < 0 {
            let life = *life;
            if g.generic_entities[i].state[1] == 0 {
                self.lightning_seen(g, id, dim, at);
                return false;
            }
            if life < -(g.world.rand_int(10) as i32) {
                let e = &mut g.generic_entities[i];
                (e.state[0], e.state[1]) = (1, e.state[1] - 1);
                self.lightning_fire(g, id, dim, here, 0, only_seen, interner);
            }
        }
        let Some(i) = find(g) else { return true };
        if g.generic_entities[i].state[0] >= 0 && !only_seen {
            let b = Aabb { min: [at[0] - 3.0, at[1] - 3.0, at[2] - 3.0], max: [at[0] + 3.0, at[1] + 9.0, at[2] + 3.0] };
            let l = self.living_in(g, dim, &b);
            let by = g.generic_entities[i].state[3];
            let victims: Vec<_> = if by >= 0 { l.iter().filter_map(|e| g.subject(*e)).collect() } else { Vec::new() };
            for e in l {
                self.thunder_hit(g, e, id, interner);
            }
            for t in self.things_in(g, dim, &b) {
                self.burn_thing(g, t);
            }
            let hit = |v: &crate::mob_ai::VehicleEntity| {
                v.dimension == dim && atomic_data::entity_def(v.entity_type_id).is_some_and(|d| Aabb::of_entity(v.x, v.y, v.z, d.width as f64, d.height as f64).intersects(&b))
            };
            let carts: Vec<i32> = g.vehicles.iter().filter(|v| hit(v)).map(|v| v.entity_id).collect();
            for v in carts {
                self.hurt_vehicle(g, v, 5.0, super::living::damage_tags(super::living::damage_id("lightning_bolt")), None, interner);
            }
            if by >= 0 {
                self.criterion(g, by, "channeled_lightning", &|g, v, p| {
                    v["victims"].as_array().into_iter().flatten().all(|c| victims.iter().any(|s| about(g, c, s, p.pos)))
                });
            }
        }
        true
    }

    fn lightning_seen(&self, g: &mut TenantInner, id: i32, dim: Dimension, at: [f64; 3]) {
        let near = |p: [f64; 3]| (0..3).map(|k| (p[k] - at[k]).powi(2)).sum::<f64>();
        let who: Vec<i32> =
            g.players.values().filter(|p| p.dimension == dim && near([p.x, p.y, p.z]) < 256.0 * 256.0).map(|p| p.entity_id).collect();
        if who.is_empty() {
            return;
        }
        let fires = g.generic_entities.iter().find(|e| e.entity_id == id).map_or(0, |e| e.state[4]);
        let b = Aabb { min: at.map(|v| v - 15.0), max: [at[0] + 15.0, at[1] + 21.0, at[2] + 15.0] };
        let around: Vec<_> = self.living_in(g, dim, &b).into_iter().filter_map(|e| g.subject(e)).collect();
        for p in who {
            self.criterion(g, p, "lightning_strike", &|g, v, s| {
                let bolt = v["lightning"].as_array().into_iter().flatten().all(|c| {
                    let q = &c["predicate"];
                    let ok = |v: &Value, x: f64| v.is_null() || super::advancements::within(v, x);
                    ok(&q["type_specific"]["blocks_set_on_fire"], fires as f64)
                        && (q["distance"].is_null() || super::advancements::apart(&q["distance"], s.pos, at))
                });
                bolt && (v["bystander"].is_null() || around.iter().any(|e| about(g, &v["bystander"], e, s.pos)))
            });
        }
    }

    /// `LightningBolt.spawnFire`
    #[allow(clippy::too_many_arguments)]
    fn lightning_fire(&self, g: &mut TenantInner, id: i32, dim: Dimension, at: BlockPos, more: i32, only_seen: bool, interner: &SectionInterner) {
        if only_seen || !g.gamerules.get_bool(rule::DO_FIRE_TICK) {
            return;
        }
        let mut lit = 0;
        for k in 0..=more {
            let w = g.world_for_mut(dim);
            let mut r = |on: bool| if on { w.rand_int(3) as i32 - 1 } else { 0 };
            let p = BlockPos::new(at.x + r(k > 0), at.y + r(k > 0), at.z + r(k > 0));
            let fire = behavior::fire_state(w, p);
            if blocks::is_air(w.get_block(p)) && behavior::can_survive(w, p, fire) {
                self.set_state(g, dim, interner, p, fire, 11);
                lit += 1;
            }
        }
        if let Some(e) = g.generic_entities.iter_mut().find(|e| e.entity_id == id) {
            e.state[4] += lit;
        }
    }

    /// `powerLightningRod` and `clearCopperOnLightningStrike`
    fn strike_block(&self, g: &mut TenantInner, dim: Dimension, at: BlockPos, interner: &SectionInterner) {
        use atomic_world::vredstone::Dir;
        let comp = self.compression();
        let st = g.world_for_mut(dim).get_block(at);
        let rod = name(st) == "lightning_rod";
        let mut base = at;
        if rod {
            let d = prop(st, "facing").and_then(Dir::from_name).unwrap_or(Dir::Up);
            self.world_act(g, dim, interner, |w, cx| atomic_world::vredstone::strike_rod(w, cx, at, st));
            g.level_event(dim, 3002, at, d.axis() as i32, false, comp);
            base = super::container::rel(at, d.opposite());
        }
        let copper = |st: u16| {
            let n = name(st);
            n.contains("copper") && !n.starts_with("waxed_") && !n.contains("ore") && !n.contains("raw")
        };
        let mut st = g.world_for_mut(dim).get_block(base);
        if !copper(st) {
            return;
        }
        while let Some(b) = atomic_data::scrape_copper_state(st) {
            st = b;
        }
        self.set_state(g, dim, interner, base, st, 3);
        for _ in 0..g.world_for_mut(dim).rand_int(3) + 3 {
            let mut p = base;
            for _ in 0..g.world_for_mut(dim).rand_int(8) + 1 {
                let w = g.world_for_mut(dim);
                let next = (0..10).find_map(|_| {
                    let mut r = || w.rand_int(3) as i32 - 1;
                    let q = BlockPos::new(p.x + r(), p.y + r(), p.z + r());
                    copper(w.get_block(q)).then_some(q)
                });
                let Some(q) = next else { break };
                if let Some(b) = atomic_data::scrape_copper_state(g.world_for_mut(dim).get_block(q)) {
                    self.set_state(g, dim, interner, q, b, 3);
                }
                g.level_event(dim, 3002, q, -1, false, comp);
                p = q;
            }
        }
    }

    /// `Entity.thunderHit`
    fn thunder_hit(&self, g: &mut TenantInner, e: i32, bolt: i32, interner: &SectionInterner) {
        if let Some(p) = g.players.get_mut(&e) {
            p.vitals.fire_ticks += 1;
            if p.vitals.fire_ticks == 1 {
                p.vitals.fire_ticks = 160;
            }
            self.hurt_by_id(g, e, 5.0, "lightning_bolt", interner);
            return;
        }
        let Some(i) = g.mobs.iter().position(|m| m.entity_id == e) else { return };
        let peaceful = g.settings.difficulty == 0;
        let kind = g.mobs[i].def().name;
        match kind {
            "armor_stand" => return,
            "turtle" => {
                self.hurt_by_id(g, e, f32::MAX, "lightning_bolt", interner);
                return;
            }
            "mooshroom" => {
                // Once per bolt
                let m = &mut g.mobs[i];
                if m.keep_mut().struck != bolt {
                    m.keep_mut().struck = bolt;
                    m.variant = 1 - m.variant.clamp(0, 1);
                    let (dim, at) = (m.dimension, (m.x, m.y, m.z));
                    g.play_sound(dim, at, "entity.mooshroom.convert", 6, 2.0, 1.0, None, self.compression());
                }
                return;
            }
            "pig" if !peaceful => {
                if let Some(n) = self.convert_mob(g, i, "zombified_piglin") {
                    if let Some(m) = g.mobs.iter_mut().find(|m| m.entity_id == n) {
                        let gear = m.equipment.get_or_insert_with(|| Box::new([ItemStack::EMPTY; 8]));
                        if gear[0].is_empty() {
                            gear[0] = atomic_data::item_id_by_name("golden_sword").map_or(ItemStack::EMPTY, |i| ItemStack::new(i as i32, 1));
                        }
                        m.ext_mut().persistence_required = true;
                    }
                }
                return;
            }
            "villager" if !peaceful => {
                if let Some(n) = self.convert_mob(g, i, "witch") {
                    if let Some(m) = g.mobs.iter_mut().find(|m| m.entity_id == n) {
                        m.ext_mut().persistence_required = true;
                        m.equipment = None;
                    }
                }
                return;
            }
            _ => {}
        }
        if g.mobs[i].def().flags & atomic_data::entity_flags::FIRE_IMMUNE == 0 {
            g.mobs[i].fire_ticks += 1;
            if g.mobs[i].fire_ticks == 1 {
                g.mobs[i].fire_ticks = 160;
            }
            self.hurt_by_id(g, e, 5.0, "lightning_bolt", interner);
        }
        if kind == "creeper" {
            if let Some(m) = g.mobs.iter_mut().find(|m| m.entity_id == e) {
                m.charged = true;
            }
        }
    }

    /// Items and orbs in a box.
    fn things_in(&self, g: &TenantInner, dim: Dimension, b: &Aabb) -> Vec<i32> {
        let items = g.dropped_items.iter().filter(|i| i.dimension == dim && Aabb::of_entity(i.x, i.y, i.z, 0.25, 0.25).intersects(b)).map(|i| i.entity_id);
        let orbs = g.xp_orbs.iter().filter(|i| i.dimension == dim && Aabb::of_entity(i.x, i.y, i.z, 0.5, 0.5).intersects(b)).map(|i| i.entity_id);
        items.chain(orbs).collect()
    }

    /// Items and orbs do not outlast five points of damage.
    fn burn_thing(&self, g: &mut TenantInner, id: i32) {
        let lasts = |s: &ItemStack| atomic_protocol::items::item_name(s.item_id).starts_with("netherite") || atomic_protocol::items::item_name(s.item_id) == "ancient_debris";
        g.dropped_items.retain(|i| i.entity_id != id || lasts(&i.item));
        g.xp_orbs.retain(|i| i.entity_id != id);
    }
}

//! Vibrations: who hears a game event, and what sculk sensors, shriekers and catalysts do about it
//! (`VibrationSystem`, `SculkShriekerBlockEntity`, `SculkCatalystBlockEntity`, `WardenSpawnTracker`).

use super::entity_nbt::uuid_tag;
use super::entity_state::uuid_from;
use super::nbt::{Compound, Tag};
use crate::combat::effect_id;
use crate::tenant::{TenantInner, TenantRuntime};
use atomic_protocol::ids::play_cb;
use atomic_protocol::types::{build_packet, BlockPos};
use atomic_world::sculk::{self as sk, Cursor, Event, Heard};
use atomic_world::vredstone::{bname, flag, tagged};
use atomic_world::Dimension;
use rustc_hash::FxHashMap;
use uuid::Uuid;

/// `VibrationInfo`
#[derive(Debug, Clone)]
pub struct Vibration {
    pub event: Event,
    pub distance: f32,
    pub at: [f64; 3],
    pub source: Option<Uuid>,
    pub owner: Option<Uuid>,
    pub by: i32,
}

/// `VibrationSystem.Data`: what a listener picks from this tick, and what is on its way.
#[derive(Debug, Clone, Default)]
pub struct Ears {
    pub pick: Option<(Vibration, u64)>,
    pub coming: Option<Vibration>,
    pub delay: i32,
}

impl Ears {
    pub fn idle(&self) -> bool {
        self.pick.is_none() && self.coming.is_none()
    }

    /// `VibrationSelector.addCandidate`
    pub fn offer(&mut self, v: Vibration, now: u64) {
        let better = match &self.pick {
            None => true,
            Some((_, t)) if *t != now => false,
            Some((o, _)) => v.distance < o.distance || v.distance <= o.distance && v.event.frequency() > o.event.frequency(),
        };
        if better {
            self.pick = Some((v, now));
        }
    }
}

#[derive(Debug, Default)]
pub struct Sculk {
    /// Blocks with a vibration on its way.
    pub ears: FxHashMap<(Dimension, BlockPos), Ears>,
    /// Charge catalysts are spreading.
    pub spreading: FxHashMap<(Dimension, BlockPos), Vec<Cursor>>,
    /// Players who sneaked past a sensor.
    avoided: Vec<i32>,
}

/// `WardenSpawnTracker`
#[derive(Debug, Clone, Copy, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Warned {
    pub since: i32,
    pub level: i32,
    pub cooldown: i32,
}

impl Warned {
    pub fn tick(&mut self) {
        if self.since >= 12000 {
            self.level = (self.level - 1).max(0);
            self.since = 0;
        } else {
            self.since += 1;
        }
        self.cooldown = (self.cooldown - 1).max(0);
    }
}

/// What listeners want to know about the entity behind an event.
#[derive(Debug, Clone, Copy, Default)]
struct Source {
    uuid: Option<Uuid>,
    owner: Option<Uuid>,
    /// `SculkShriekerBlockEntity.tryGetPlayer`
    player: Option<i32>,
    spectator: bool,
    careful: bool,
    dampens: bool,
}

pub fn block_of(p: [f64; 3]) -> BlockPos {
    BlockPos::new(p[0].floor() as i32, p[1].floor() as i32, p[2].floor() as i32)
}

pub fn mid(p: BlockPos) -> [f64; 3] {
    [p.x as f64 + 0.5, p.y as f64 + 0.5, p.z as f64 + 0.5]
}

pub fn dist2(a: BlockPos, b: BlockPos) -> i64 {
    let d = [(a.x - b.x) as i64, (a.y - b.y) as i64, (a.z - b.z) as i64];
    d[0] * d[0] + d[1] * d[1] + d[2] * d[2]
}

impl TenantInner {
    fn source_of(&self, id: i32) -> Source {
        if id < 0 {
            return Source::default();
        }
        if let Some(p) = self.players.get(&id) {
            return Source {
                uuid: Some(p.uuid),
                player: Some(id),
                spectator: p.gamemode == 3,
                careful: p.vitals.is_sneaking,
                ..Default::default()
            };
        }
        let driver = || self.driver(id).filter(|d| self.players.contains_key(d));
        let owned = |uuid: Option<Uuid>, by: i32| {
            let of = |i: i32| self.players.get(&i).map(|p| p.uuid).or_else(|| self.mobs.iter().find(|m| m.entity_id == i).map(|m| m.uuid));
            Source { uuid, owner: of(by), player: Some(by).filter(|b| self.players.contains_key(b)), ..Default::default() }
        };
        if let Some(m) = self.mobs.iter().find(|m| m.entity_id == id) {
            return Source { uuid: Some(m.uuid), player: driver(), dampens: m.def().name == "warden", ..Default::default() };
        }
        if let Some(a) = self.arrows.iter().find(|a| a.entity_id == id) {
            return owned(Some(a.uuid), a.shooter_id);
        }
        if let Some(i) = self.dropped_items.iter().find(|i| i.entity_id == id) {
            let dampens = super::interact::item_tagged(&i.item, "dampens_vibrations");
            let thrower = self.extras.get(&id).and_then(|e| uuid_from(e.get("Thrower")));
            let player = thrower.and_then(|t| self.players.values().find(|p| p.uuid == t)).map(|p| p.entity_id);
            return Source { uuid: Some(i.uuid), player, dampens, ..Default::default() };
        }
        if let Some(v) = self.vehicles.iter().find(|v| v.entity_id == id) {
            return Source { uuid: Some(v.uuid), player: driver(), ..Default::default() };
        }
        if let Some(h) = self.hooks.iter().find(|h| h.id == id) {
            return owned(None, h.owner);
        }
        if let Some(e) = self.generic_entities.iter().find(|e| e.entity_id == id) {
            return Source { uuid: Some(e.uuid), ..Default::default() };
        }
        Source::default()
    }

    /// Whether anybody in a dimension hears game events.
    #[inline]
    pub fn listening(&self, dim: Dimension) -> bool {
        self.world_for(dim).is_some_and(|w| w.listening())
    }

    /// `Level.gameEvent(event, pos, context)`; `state` is the affected block, 0 for none.
    #[inline]
    pub fn game_event(&mut self, dim: Dimension, event: Event, at: [f64; 3], by: i32, state: u16) {
        if self.listening(dim) {
            self.hear(dim, Heard { event, at, by, state });
        }
    }

    /// An event at a block.
    #[inline]
    pub fn block_event(&mut self, dim: Dimension, event: Event, pos: BlockPos, by: i32) {
        self.game_event(dim, event, mid(pos), by, 0);
    }

    /// `Entity.gameEvent(event, by)`: at the feet of `id`.
    pub fn entity_event(&mut self, event: Event, id: i32, by: i32) {
        if !self.world.listening() && !self.listening(Dimension::TheNether) && !self.listening(Dimension::TheEnd) {
            return;
        }
        if let Some((dim, at)) = self.place_of(id) {
            self.game_event(dim, event, at, by, 0);
        }
    }

    pub fn place_of(&self, id: i32) -> Option<(Dimension, [f64; 3])> {
        if let Some(p) = self.players.get(&id) {
            return Some((p.dimension, [p.x, p.y, p.z]));
        }
        macro_rules! find {
            ($($l:ident)*) => { $(if let Some(m) = self.$l.iter().find(|m| m.entity_id == id) {
                return Some((m.dimension, [m.x, m.y, m.z]));
            })* };
        }
        find!(mobs vehicles arrows generic_entities dropped_items);
        None
    }

    /// Nothing arrives at a block that has been replaced.
    pub fn forget_deafened(&mut self) {
        for dim in [Dimension::Overworld, Dimension::TheNether, Dimension::TheEnd] {
            if self.world_for(dim).is_some_and(|w| !w.deafened.is_empty()) {
                for p in std::mem::take(&mut self.world_for_mut(dim).deafened) {
                    self.sculk.ears.remove(&(dim, p));
                    self.sculk.spreading.remove(&(dim, p));
                }
            }
        }
    }

    /// `GameEventDispatcher.post` for everything but catalysts, which only care about deaths.
    pub fn hear(&mut self, dim: Dimension, h: Heard) {
        self.forget_deafened();
        let s = self.source_of(h.by);
        if s.spectator {
            return;
        }
        let now = self.meta.world_age.max(0) as u64;
        let from = block_of(h.at);
        let Some(w) = self.world_for(dim) else { return };
        let muffled = s.dampens || h.state != 0 && tagged(h.state, "dampens_vibrations");
        let mut hits: Vec<(BlockPos, bool)> = Vec::new();
        for &p in &w.listeners {
            let d = dist2(p, from);
            if d > 256 {
                continue;
            }
            let st = w.get_block(p);
            let sensor = sk::is_sensor(st);
            let r = if sensor { sk::radius_of(st) as i64 } else { 8 };
            if d > r * r || !sensor && bname(st) != "sculk_shrieker" {
                continue;
            }
            let listens = if sensor { h.event.frequency() != 0 } else { h.event == Event::TendrilsClicking };
            if !listens || self.sculk.ears.get(&(dim, p)).is_some_and(|e| e.coming.is_some()) {
                continue;
            }
            if s.careful && h.event.careful() {
                if sensor {
                    hits.push((p, true));
                }
                continue;
            }
            if muffled {
                continue;
            }
            let ready = if sensor {
                !(p == from && matches!(h.event, Event::BlockDestroy | Event::BlockPlace)) && sk::can_activate(st)
            } else {
                !flag(st, "shrieking") && s.player.is_some()
            };
            if ready {
                hits.push((p, false));
            }
        }
        if hits.is_empty() && !w.mobs_listen {
            return;
        }
        hits.sort_by_key(|k| (k.0.x, k.0.y, k.0.z));
        for (p, avoided) in hits {
            if avoided {
                if self.players.contains_key(&h.by) && !self.sculk.avoided.contains(&h.by) {
                    self.sculk.avoided.push(h.by);
                }
                continue;
            }
            let b = self.back_signal(dim, p, now);
            if b != 0 && b != h.event.frequency() {
                continue;
            }
            if self.world_for(dim).is_some_and(|w| sk::occluded(w, from, p)) {
                continue;
            }
            self.schedule_vibration(dim, p, h, s, now);
        }
        if self.world_for(dim).is_some_and(|w| w.mobs_listen) && !muffled && !(s.careful && h.event.careful()) {
            crate::mob::warden::hear(self, dim, h, s.uuid, s.owner, now);
        }
    }

    /// What a calibrated sensor is set to by the signal behind it.
    fn back_signal(&mut self, dim: Dimension, p: BlockPos, now: u64) -> u8 {
        let w = self.world_for_mut(dim);
        let st = w.get_block(p);
        let mut b = 0;
        if bname(st) == "calibrated_sculk_sensor" {
            let interner = atomic_world::section::SectionInterner::global().clone();
            w.redstone_action(now, &interner, |w, cx| b = sk::back_signal(w, cx, p, st));
        }
        b
    }

    fn schedule_vibration(&mut self, dim: Dimension, p: BlockPos, h: Heard, s: Source, now: u64) {
        let m = mid(p);
        let d = (0..3).map(|i| (m[i] - h.at[i]).powi(2)).sum::<f64>().sqrt() as f32;
        let v = Vibration { event: h.event, distance: d, at: h.at, source: s.uuid, owner: s.owner, by: h.by };
        self.sculk.ears.entry((dim, p)).or_default().offer(v, now);
    }

    /// `SculkSensorBlock.stepOn`: heard whatever is in between.
    pub(crate) fn sensor_stepped(&mut self, dim: Dimension, pos: BlockPos, id: i32) {
        let Some((_, at)) = self.place_of(id) else { return };
        if !sk::can_activate(self.world_for_mut(dim).get_block(pos)) {
            return;
        }
        let now = self.meta.world_age.max(0) as u64;
        if self.back_signal(dim, pos, now) > 1 {
            return;
        }
        let s = self.source_of(id);
        self.schedule_vibration(dim, pos, Heard { event: Event::Step, at, by: id, state: 0 }, s, now);
    }
}

/// `VibrationParticleOption` towards a block, or an entity and how far up it listens.
pub(crate) fn vibration_particle(rt: &TenantRuntime, g: &TenantInner, dim: Dimension, from: [f64; 3], to: Result<BlockPos, (i32, f32)>, ticks: i32) {
    let id = super::cmd_admin::particle_id("vibration").unwrap_or(0);
    let pkt = build_packet(play_cb::LEVEL_PARTICLES, rt.compression(), |w| {
        w.write_bool(false);
        w.write_bool(false);
        from.iter().for_each(|v| w.write_f64(*v));
        (0..4).for_each(|_| w.write_f32(0.0));
        w.write_i32(1);
        w.write_varint(id);
        match to {
            Ok(p) => {
                w.write_varint(0);
                w.write_position(p);
            }
            Err((id, up)) => {
                w.write_varint(1);
                w.write_varint(id);
                w.write_f32(up);
            }
        }
        w.write_varint(ticks);
    });
    for p in g.players.values().filter(|p| p.dimension == dim) {
        let c = [p.x.floor() + 0.5, p.y.floor() + 0.5, p.z.floor() + 0.5];
        if (0..3).map(|i| (c[i] - from[i]).powi(2)).sum::<f64>() < 1024.0 {
            let _ = p.tx.try_send(pkt.clone());
        }
    }
}

impl TenantRuntime {
    /// `VibrationSystem.Ticker` and `SculkSpreader` of the blocks that have something to do.
    pub(crate) fn tick_sculk(&self, g: &mut TenantInner) {
        g.forget_deafened();
        for id in std::mem::take(&mut g.sculk.avoided) {
            self.criterion(g, id, "avoid_vibration", &|_, _, _| true);
        }
        if g.sculk.ears.is_empty() && g.sculk.spreading.is_empty() {
            return;
        }
        let now = g.meta.world_age.max(0) as u64;
        let mut l: Vec<_> = g.sculk.ears.keys().copied().collect();
        l.sort_by_key(|(d, p)| (*d as u8, p.x, p.y, p.z));
        for (dim, pos) in l {
            self.tick_ears(g, dim, pos, now);
        }
        let mut l: Vec<_> = g.sculk.spreading.keys().copied().collect();
        l.sort_by_key(|(d, p)| (*d as u8, p.x, p.y, p.z));
        for (dim, pos) in l {
            if !super::block_entities::ticks_here(g, dim, pos) {
                continue;
            }
            let Some(mut c) = g.sculk.spreading.remove(&(dim, pos)) else { continue };
            if bname(g.world_for_mut(dim).get_block(pos)) != "sculk_catalyst" {
                continue;
            }
            let interner = self.interner.clone();
            self.world_act(g, dim, &interner, |w, cx| atomic_world::live::spread_sculk(w, cx, pos, &mut c));
            if !c.is_empty() {
                g.sculk.spreading.insert((dim, pos), c);
            }
        }
    }

    fn tick_ears(&self, g: &mut TenantInner, dim: Dimension, pos: BlockPos, now: u64) {
        let st = g.world_for_mut(dim).get_block(pos);
        if !atomic_world::overlay::listens(st) {
            g.sculk.ears.remove(&(dim, pos));
            return;
        }
        if !super::block_entities::ticks_here(g, dim, pos) {
            return;
        }
        let Some(e) = g.sculk.ears.get_mut(&(dim, pos)) else { return };
        if e.coming.is_none() {
            if let Some((v, _)) = e.pick.take_if(|p| p.1 < now) {
                e.delay = v.distance.floor() as i32;
                let (from, ticks) = (v.at, e.delay);
                e.coming = Some(v);
                vibration_particle(self, g, dim, from, Ok(pos), ticks);
            }
        }
        let Some(e) = g.sculk.ears.get_mut(&(dim, pos)) else { return };
        if e.coming.is_none() {
            if e.pick.is_none() {
                g.sculk.ears.remove(&(dim, pos));
            }
            return;
        }
        e.delay = (e.delay - 1).max(0);
        if e.delay > 0 {
            return;
        }
        // requiresAdjacentChunksToBeTicking
        let around = [(-16, -16), (-16, 16), (16, -16), (16, 16)];
        if !around.iter().all(|(x, z)| super::block_entities::ticks_here(g, dim, BlockPos::new(pos.x + x, pos.y, pos.z + z))) {
            return;
        }
        let Some(v) = g.sculk.ears.get_mut(&(dim, pos)).and_then(|e| e.coming.take()) else { return };
        if g.sculk.ears.get(&(dim, pos)).is_some_and(Ears::idle) {
            g.sculk.ears.remove(&(dim, pos));
        }
        if bname(st) == "sculk_shrieker" {
            let by = g.source_of(v.by).player.or_else(|| v.owner.and_then(|o| g.players.values().find(|p| p.uuid == o)).map(|p| p.entity_id));
            self.try_shriek(g, dim, pos, by);
        } else if sk::can_activate(st) {
            let f = v.event.frequency();
            let far = (dist2(block_of(v.at), pos) as f64).sqrt() as f32;
            let power = sk::strength(far, sk::radius_of(st));
            g.block_entity_extra.entry((dim, pos)).or_default().put("last_vibration_frequency", Tag::Int(f as i32));
            g.block_entities.entry((dim, pos)).or_insert(crate::inventory::BlockEntityState::Generic);
            g.survival_dirty = true;
            let interner = self.interner.clone();
            g.world_for_mut(dim).container_signals.insert(pos, f);
            self.world_act(g, dim, &interner, |w, cx| sk::activate(w, cx, pos, power, f, v.by));
        }
    }

    // -----------------------------------------------------------------------------------------
    // Shriekers
    // -----------------------------------------------------------------------------------------

    pub(crate) fn shrieker_stepped(&self, g: &mut TenantInner, dim: Dimension, pos: BlockPos, id: i32) {
        let by = g.source_of(id).player;
        self.try_shriek(g, dim, pos, by);
    }

    fn can_respond(&self, g: &TenantInner, st: u16) -> bool {
        flag(st, "can_summon")
            && g.settings.difficulty != 0
            && super::gamerules::GameRules::index_of("doWardenSpawning").is_none_or(|i| g.gamerules.get_bool(i))
    }

    /// `SculkShriekerBlockEntity.tryShriek`
    fn try_shriek(&self, g: &mut TenantInner, dim: Dimension, pos: BlockPos, by: Option<i32>) {
        let Some(by) = by.filter(|b| g.players.get(b).is_some_and(|p| p.dimension == dim)) else { return };
        let st = g.world_for_mut(dim).get_block(pos);
        if bname(st) != "sculk_shrieker" || flag(st, "shrieking") {
            return;
        }
        let warned = if self.can_respond(g, st) { self.try_warn(g, dim, pos, by) } else { Some(0) };
        g.block_entity_extra.entry((dim, pos)).or_default().put("warning_level", Tag::Int(warned.unwrap_or(0)));
        g.block_entities.entry((dim, pos)).or_insert(crate::inventory::BlockEntityState::Generic);
        g.survival_dirty = true;
        if warned.is_some() {
            let interner = self.interner.clone();
            self.world_act(g, dim, &interner, |w, cx| sk::shriek(w, cx, pos, by));
        }
    }

    /// `WardenSpawnTracker.tryWarn`
    fn try_warn(&self, g: &mut TenantInner, dim: Dimension, pos: BlockPos, by: i32) -> Option<i32> {
        let c = mid(pos);
        let b = atomic_world::physics::Aabb { min: c.map(|v| v - 24.0), max: c.map(|v| v + 24.0) };
        if g.mobs.iter().any(|m| m.dimension == dim && m.def().name == "warden" && super::dispenser::mob_box(m).intersects(&b)) {
            return None;
        }
        let near: Vec<i32> = g
            .players
            .values()
            .filter(|p| {
                let d = (p.x - c[0]).powi(2) + (p.y - c[1]).powi(2) + (p.z - c[2]).powi(2);
                p.entity_id == by || p.dimension == dim && p.gamemode != 3 && !p.vitals.is_dead && d < 256.0
            })
            .map(|p| p.entity_id)
            .collect();
        if near.iter().any(|i| g.players[i].warned.cooldown > 0) {
            return None;
        }
        let level = (near.iter().map(|i| g.players[i].warned.level).max().unwrap_or(0) + 1).clamp(0, 4);
        for i in near {
            if let Some(p) = g.players.get_mut(&i) {
                p.warned = Warned { since: 0, level, cooldown: 200 };
            }
        }
        Some(level)
    }

    /// `SculkShriekerBlockEntity.tryRespond`, when the shriek is over or the block gone.
    pub(crate) fn shriek_over(&self, g: &mut TenantInner, dim: Dimension, pos: BlockPos, st: u16) {
        let level = g.block_entity_extra.get(&(dim, pos)).and_then(|e| e.get("warning_level")).and_then(Tag::as_f64).unwrap_or(0.0) as i32;
        if level <= 0 || !self.can_respond(g, st) {
            return;
        }
        if level < 4 || !crate::mob::warden::emerge(self, g, dim, pos) {
            let s = ["nearby_close", "nearby_closer", "nearby_closest", "listening_angry"][(level - 1).min(3) as usize];
            let w = g.world_for_mut(dim);
            let mut r = || w.rand_int(21) as i32 - 10;
            let at = ((pos.x + r()) as f64, (pos.y + r()) as f64, (pos.z + r()) as f64);
            g.play_sound(dim, at, &format!("entity.warden.{s}"), 5, 5.0, 1.0, None, self.compression());
        }
        self.darken(g, dim, mid(pos), 40.0);
    }

    /// `Warden.applyDarknessAround`
    pub(crate) fn darken(&self, g: &mut TenantInner, dim: Dimension, c: [f64; 3], radius: f64) {
        for p in g.players.values_mut() {
            let d = (p.x - c[0]).powi(2) + (p.y - c[1]).powi(2) + (p.z - c[2]).powi(2);
            if p.dimension != dim || !matches!(p.gamemode, 0 | 2) || d >= radius * radius {
                continue;
            }
            let left = p.vitals.effects.list.iter().find(|e| e.effect_id == effect_id::DARKNESS).map(|e| e.duration_ticks);
            if left.is_none_or(|l| l != -1 && l <= 199) {
                p.vitals.effects.add_with(effect_id::DARKNESS, 0, 260, 0);
            }
        }
    }

    // -----------------------------------------------------------------------------------------
    // Catalysts
    // -----------------------------------------------------------------------------------------

    /// `ENTITY_DIE`; true when a catalyst took the experience. `xp` is 0 where none would drop.
    pub(crate) fn died_near(&self, g: &mut TenantInner, id: i32, dim: Dimension, at: [f64; 3], xp: i32) -> bool {
        if !g.listening(dim) {
            return false;
        }
        g.game_event(dim, Event::EntityDie, at, id, 0);
        let from = block_of(at);
        let Some(w) = g.world_for(dim) else { return false };
        let near = |p: BlockPos| {
            let m = mid(p);
            (0..3).map(|i| (m[i] - at[i]).powi(2)).sum::<f64>()
        };
        let c = w
            .listeners
            .iter()
            .copied()
            .filter(|p| dist2(*p, from) <= 64 && bname(w.get_block(*p)) == "sculk_catalyst")
            .min_by(|a, b| near(*a).total_cmp(&near(*b)).then((a.x, a.y, a.z).cmp(&(b.x, b.y, b.z))));
        let Some(c) = c else { return false };
        if xp > 0 {
            let l = g.sculk.spreading.entry((dim, c)).or_default();
            atomic_world::worldgen::feature::sculk::add_cursors(l, block_of([at[0], at[1] + 0.5, at[2]]), xp);
        }
        let interner = self.interner.clone();
        self.world_act(g, dim, &interner, |w, cx| sk::bloom(w, cx, c));
        self.send_particles(g, dim, "sculk_soul", [c.x as f64 + 0.5, c.y as f64 + 1.15, c.z as f64 + 0.5], 2, [0.2, 0.0, 0.2], 0.0);
        true
    }
}

// ---------------------------------------------------------------------------------------------
// NBT
// ---------------------------------------------------------------------------------------------

fn vibration_nbt(v: &Vibration) -> Tag {
    let mut c = Compound::new();
    c.put("game_event", Tag::String(format!("minecraft:{}", v.event.name())));
    c.put("distance", Tag::Float(v.distance));
    c.put("pos", Tag::List(v.at.iter().map(|x| Tag::Double(*x)).collect()));
    if let Some(u) = v.source {
        c.put("source", uuid_tag(u));
    }
    if let Some(u) = v.owner {
        c.put("projectile_owner", uuid_tag(u));
    }
    Tag::Compound(c)
}

/// `VibrationSystem.Data.CODEC`
pub fn ears_nbt(e: Option<&Ears>) -> Tag {
    let mut c = Compound::new();
    if let Some(v) = e.and_then(|e| e.coming.as_ref()) {
        c.put("event", vibration_nbt(v));
    }
    let pick = e.and_then(|e| e.pick.as_ref());
    let mut s = Compound::new();
    if let Some((v, _)) = pick {
        s.put("event", vibration_nbt(v));
    }
    s.put("tick", Tag::Long(pick.map_or(-1, |p| p.1 as i64)));
    c.put("selector", Tag::Compound(s));
    c.put("event_delay", Tag::Int(e.map_or(0, |e| e.delay)));
    Tag::Compound(c)
}

pub fn ears_from(c: &Compound) -> Ears {
    let one = |t: Option<&Tag>| -> Option<Vibration> {
        let c = t?.as_compound()?;
        let Some(Tag::List(l)) = c.get("pos") else { return None };
        let p: Vec<f64> = l.iter().filter_map(Tag::as_f64).collect();
        Some(Vibration {
            event: Event::by_name(c.get("game_event")?.as_str()?)?,
            distance: c.get("distance")?.as_f64()? as f32,
            at: <[f64; 3]>::try_from(p).ok()?,
            source: uuid_from(c.get("source")),
            owner: uuid_from(c.get("projectile_owner")),
            by: -1,
        })
    };
    let sel = c.get("selector").and_then(Tag::as_compound);
    let tick = sel.and_then(|s| s.get("tick")).and_then(Tag::as_f64).unwrap_or(-1.0);
    Ears {
        pick: one(sel.and_then(|s| s.get("event"))).map(|v| (v, tick.max(0.0) as u64)),
        coming: one(c.get("event")),
        delay: c.get("event_delay").and_then(Tag::as_f64).unwrap_or(0.0).max(0.0) as i32,
    }
}

/// `SculkSpreader.save`
pub fn cursors_nbt(l: Option<&Vec<Cursor>>) -> Tag {
    let one = |c: &Cursor| {
        let mut n = Compound::new();
        n.put("pos", Tag::IntArray(vec![c.pos.x, c.pos.y, c.pos.z]));
        n.put("charge", Tag::Int(c.charge));
        n.put("decay_delay", Tag::Int(c.decay));
        n.put("update_delay", Tag::Int(c.delay));
        if let Some(f) = &c.faces {
            n.put("facings", Tag::List(f.iter().map(|d| Tag::String(d.name().into())).collect()));
        }
        Tag::Compound(n)
    };
    Tag::List(l.into_iter().flatten().map(one).collect())
}

pub fn cursors_from(t: Option<&Tag>) -> Vec<Cursor> {
    let Some(Tag::List(l)) = t else { return Vec::new() };
    let one = |t: &Tag| {
        let c = t.as_compound()?;
        let num = |k: &str, d: f64| c.get(k).and_then(Tag::as_f64).unwrap_or(d) as i32;
        let Some(Tag::IntArray(p)) = c.get("pos") else { return None };
        let faces = match c.get("facings") {
            Some(Tag::List(f)) => Some(f.iter().filter_map(|t| atomic_world::vredstone::Dir::from_name(t.as_str()?)).collect()),
            _ => None,
        };
        let pos = BlockPos::new(*p.first()?, *p.get(1)?, *p.get(2)?);
        Some(Cursor { pos, charge: num("charge", 0.0).clamp(0, 1000), decay: num("decay_delay", 1.0).clamp(0, 1), delay: num("update_delay", 0.0).max(0), faces })
    };
    l.iter().filter_map(one).take(32).collect()
}

//! Beds, respawn anchors, sleeping and respawning: `BedBlock`, `RespawnAnchorBlock`,
//! `ServerPlayer.startSleepInBed`, `SleepStatus`, `DismountHelper`, `PlayerList.respawn`.

use atomic_data::{is_instance, BlockClass as C};
use super::player_sync::{ability_flags, player_spawn_packets, spawn_info};
use atomic_protocol::packets::*;
use atomic_protocol::text::Text;
use atomic_protocol::types::{build_packet, BlockPos};
use atomic_protocol::ids::play_cb;
use atomic_world::overlay::TenantWorld;
use atomic_world::physics::{block_collisions, Aabb};
use atomic_world::section::SectionInterner;
use atomic_world::vredstone::{rel, Dir};
use atomic_world::worldgen::level::HeightmapKind;
use atomic_world::{blocks, ChunkPos, Dimension};
use rustc_hash::FxHashSet;
use serde::{Deserialize, Serialize};

use super::blast::{Blast, Interaction};
use super::interact::{Click, Use};
use crate::tenant::{sky_darken_and_angle, TenantInner, TenantRuntime};

/// `ServerPlayer.RespawnConfig`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct RespawnConfig {
    pub dim: u8,
    pub pos: (i32, i32, i32),
    pub angle: f32,
    pub forced: bool,
}

impl RespawnConfig {
    pub fn new(dim: Dimension, p: BlockPos, angle: f32, forced: bool) -> Self {
        RespawnConfig { dim: dim as u8, pos: (p.x, p.y, p.z), angle, forced }
    }

    fn block(&self) -> BlockPos {
        BlockPos::new(self.pos.0, self.pos.1, self.pos.2)
    }

    fn same_position(&self, o: &Self) -> bool {
        self.dim == o.dim && self.pos == o.pos
    }
}

/// `Player.sleepCounter` and the bed slept in.
#[derive(Debug, Clone, Copy, Default)]
pub struct Sleep {
    pub bed: Option<BlockPos>,
    pub counter: i32,
}

/// `SleepStatus`.
#[derive(Debug, Clone, Copy, Default)]
pub struct SleepStatus {
    active: i32,
    sleeping: i32,
}

impl SleepStatus {
    fn needed(&self, percentage: i32) -> i32 {
        ((self.active * percentage) as f32 / 100.0).ceil().max(1.0) as i32
    }
}

/// Ticks a player who never reports its level as loaded stays protected.
pub const CLIENT_LOAD_TIMEOUT: u8 = 60;

fn prop(st: u16, name: &str) -> Option<&'static str> {
    atomic_data::block_state::get_property(st, name)
}

fn with(st: u16, name: &str, v: &str) -> u16 {
    atomic_data::block_state::with_property(st, name, v).unwrap_or(st)
}

fn name_of(st: u16) -> &'static str {
    atomic_data::block_def_for_state(st).name
}

fn tagged(st: u16, tag: &str) -> bool {
    atomic_world::vredstone::tagged(st, tag)
}

fn is_bed(st: u16) -> bool {
    is_instance(st, C::BedBlock)
}

fn facing(st: u16) -> Dir {
    prop(st, "facing").and_then(Dir::from_name).unwrap_or(Dir::North)
}

/// `AABB` of a standing player at `p`.
fn standing_box(p: [f64; 3]) -> Aabb {
    Aabb { min: [p[0] - 0.3, p[1], p[2] - 0.3], max: [p[0] + 0.3, p[1] + 1.8, p[2] + 0.3] }
}

/// `EntityType.isBlockDangerous` for players.
fn dangerous(st: u16) -> bool {
    tagged(st, "fire")
        || atomic_data::state_bits::fluid_kind(st) == 2
        || matches!(name_of(st), "magma_block" | "lava_cauldron" | "wither_rose" | "sweet_berry_bush" | "cactus" | "powder_snow")
        || is_instance(st, C::CampfireBlock) && prop(st, "lit") == Some("true")
}

/// `DismountHelper.nonClimbableShape`: top of the collision shape, `None` when empty.
fn climb_top(st: u16) -> Option<f64> {
    if tagged(st, "climbable") || is_instance(st, C::TrapDoorBlock) && prop(st, "open") == Some("true") {
        return None;
    }
    atomic_data::collision_boxes(st).iter().map(|b| b[4]).reduce(f64::max)
}

/// `DismountHelper.findSafeDismountLocation` for a player.
fn safe_dismount(w: &TenantWorld, p: BlockPos, only_safe: bool) -> Option<[f64; 3]> {
    let st = w.get_block(p);
    if only_safe && dangerous(st) {
        return None;
    }
    let below = w.get_block(rel(p, Dir::Down));
    let floor = match climb_top(st) {
        Some(t) => t,
        None => match climb_top(below) {
            Some(t) if t >= 1.0 => t - 1.0,
            _ => return None,
        },
    };
    if floor >= 1.0 || only_safe && floor <= 0.0 && dangerous(below) {
        return None;
    }
    let at = [p.x as f64 + 0.5, p.y as f64 + floor, p.z as f64 + 0.5];
    if !block_collisions(w, &standing_box(at)).is_empty() {
        return None;
    }
    let inside = |q| matches!(name_of(w.get_block(q)), "end_portal" | "end_gateway");
    (!inside(p) && !inside(rel(p, Dir::Up))).then_some(at)
}

fn at_offsets(w: &TenantWorld, p: BlockPos, offsets: &[(i32, i32)], only_safe: bool) -> Option<[f64; 3]> {
    offsets.iter().find_map(|o| safe_dismount(w, BlockPos::new(p.x + o.0, p.y, p.z + o.1), only_safe))
}

/// `BedBlock.findStandUpPosition`.
fn bed_stand_up(w: &TenantWorld, p: BlockPos, dir: Dir, yaw: f32) -> Option<[f64; 3]> {
    let step = |d: Dir| {
        let q = rel(BlockPos::new(0, 0, 0), d);
        (q.x, q.z)
    };
    let cw = dir.cw();
    let (cx, cz) = step(cw);
    let f = yaw * (std::f32::consts::PI / 180.0);
    let faces = cx as f32 * -f.sin() + cz as f32 * f.cos() > 0.0;
    let (sx, sz) = step(if faces { cw.opposite() } else { cw });
    let (fx, fz) = step(dir);
    let around = [
        (sx, sz),
        (sx - fx, sz - fz),
        (sx - fx * 2, sz - fz * 2),
        (-fx * 2, -fz * 2),
        (-sx - fx * 2, -sz - fz * 2),
        (-sx - fx, -sz - fz),
        (-sx, -sz),
        (-sx + fx, -sz + fz),
        (fx, fz),
        (sx + fx, sz + fz),
    ];
    let above = [(0, 0), (-fx, -fz)];
    let below = rel(p, Dir::Down);
    if is_bed(w.get_block(below)) {
        return at_offsets(w, p, &around, true)
            .or_else(|| at_offsets(w, below, &around, true))
            .or_else(|| at_offsets(w, p, &above, true))
            .or_else(|| at_offsets(w, p, &around, false))
            .or_else(|| at_offsets(w, below, &around, false))
            .or_else(|| at_offsets(w, p, &above, false));
    }
    let all: Vec<_> = around.into_iter().chain(above).collect();
    at_offsets(w, p, &all, true).or_else(|| at_offsets(w, p, &all, false))
}

/// `RespawnAnchorBlock.findStandUpPosition`.
fn anchor_stand_up(w: &TenantWorld, p: BlockPos) -> Option<[f64; 3]> {
    const FLAT: [(i32, i32); 8] = [(0, -1), (-1, 0), (0, 1), (1, 0), (-1, -1), (1, -1), (-1, 1), (1, 1)];
    let mut all: Vec<(i32, i32, i32)> = Vec::with_capacity(25);
    for dy in [0, -1, 1] {
        all.extend(FLAT.iter().map(|o| (o.0, dy, o.1)));
    }
    all.push((0, 1, 0));
    [true, false].into_iter().find_map(|safe| {
        all.iter().find_map(|o| safe_dismount(w, BlockPos::new(p.x + o.0, p.y + o.1, p.z + o.2), safe))
    })
}

/// `noCollision(entity, box, true)`: neither blocks nor fluids.
fn free_and_dry(w: &TenantWorld, b: &Aabb) -> bool {
    if !block_collisions(w, b).is_empty() {
        return false;
    }
    let r = |lo: f64, hi: f64| lo.floor() as i32..=(hi - 1.0e-7).floor() as i32;
    !r(b.min[0], b.max[0]).any(|x| {
        r(b.min[1], b.max[1]).any(|y| {
            r(b.min[2], b.max[2]).any(|z| atomic_data::state_bits::fluid_kind(w.get_block(BlockPos::new(x, y, z))) != 0)
        })
    })
}

/// `PlayerRespawnLogic.getOverworldRespawnPos` in the live world.
fn overworld_respawn_pos(w: &TenantWorld, x: i32, z: i32) -> Option<BlockPos> {
    let min = w.dimension.min_y();
    let top = w.height(HeightmapKind::MotionBlocking, x, z) - 1;
    if top < min {
        return None;
    }
    let surface = w.height(HeightmapKind::WorldSurface, x, z) - 1;
    if surface <= top && surface > w.height(HeightmapKind::OceanFloor, x, z) - 1 {
        return None;
    }
    for y in (min..=top + 1).rev() {
        let st = w.get_block(BlockPos::new(x, y, z));
        if atomic_data::state_bits::fluid_kind(st) != 0 {
            return None;
        }
        if atomic_world::shapes::collision_face_full(st, Dir::Up) {
            return Some(BlockPos::new(x, y + 1, z));
        }
    }
    None
}

/// `ServerPlayer.adjustSpawnLocation`: a random free column within the spawn radius.
pub fn adjust_spawn(w: &mut TenantWorld, spawn: BlockPos, radius: i32, adventure: bool) -> BlockPos {
    let feet = |p: BlockPos| standing_box([p.x as f64 + 0.5, p.y as f64, p.z as f64 + 0.5]);
    if !adventure {
        let max = radius.max(0);
        let side = max * 2 + 1;
        let area = side * side;
        let coprime = if area <= 16 { area - 1 } else { 17 };
        let start = w.rand_int(area as u32) as i32;
        for i in 0..area {
            let k = (start + coprime * i) % area;
            let (x, z) = (spawn.x + k % side - max, spawn.z + k / side - max);
            if let Some(p) = overworld_respawn_pos(w, x, z).filter(|p| free_and_dry(w, &feet(*p))) {
                return p;
            }
        }
    }
    let mut p = spawn;
    while !free_and_dry(w, &feet(p)) && p.y < w.dimension.max_y() {
        p.y += 1;
    }
    while free_and_dry(w, &feet(BlockPos::new(p.x, p.y - 1, p.z))) && p.y > w.dimension.min_y() + 1 {
        p.y -= 1;
    }
    p
}

impl TenantRuntime {
    fn action_bar(&self, g: &TenantInner, eid: i32, t: Text) {
        if let Some(p) = g.players.get(&eid) {
            let _ = p.tx.try_send(encode_system_chat_text(&t, true, self.compression));
        }
    }

    /// `Level.isBrightOutside`.
    fn bright_outside(g: &TenantInner) -> bool {
        sky_darken_and_angle(g).0 < 4
    }

    /// `ServerPlayer.setRespawnPosition`.
    pub(crate) fn set_respawn(&self, g: &mut TenantInner, eid: i32, c: Option<RespawnConfig>, chat: bool) -> bool {
        let comp = self.compression;
        let Some(p) = g.players.get_mut(&eid) else { return false };
        if let Some(c) = &c {
            if chat && !p.respawn.is_some_and(|o| o.same_position(c)) {
                let t = Text::tr("block.minecraft.set_spawn", vec![]);
                let _ = p.tx.try_send(encode_system_chat_text(&t, false, comp));
            }
        }
        p.respawn = c;
        g.survival_dirty = true;
        true
    }

    /// `BedBlock.useWithoutItem`.
    pub(crate) fn use_bed(&self, g: &mut TenantInner, c: &Click, interner: &SectionInterner) -> Use {
        let mut pos = c.pos;
        let w = g.world_for_mut(c.dim);
        let mut st = w.get_block(pos);
        let block = name_of(st);
        if prop(st, "part") != Some("head") {
            pos = rel(pos, facing(st));
            st = w.get_block(pos);
            if name_of(st) != block {
                return Use::Consume;
            }
        }
        let works = c.dim == Dimension::Overworld;
        if prop(st, "occupied") == Some("true") {
            if !works {
                self.explode_bed(g, c.dim, pos, st, interner);
            } else {
                self.action_bar(g, c.eid, Text::tr("block.minecraft.bed.occupied", vec![]));
            }
            return Use::Success;
        }
        let Some(p) = g.players.get(&c.eid) else { return Use::Pass };
        if p.sleep.bed.is_some() || p.vitals.is_dead {
            return Use::Success;
        }
        if !works {
            self.explode_bed(g, c.dim, pos, st, interner);
            return Use::Success;
        }
        let dir = facing(st);
        let (x, y, z, yaw, creative) = (p.x, p.y, p.z, p.yaw, p.gamemode == 1);
        let near = |b: BlockPos| {
            (x - (b.x as f64 + 0.5)).abs() <= 3.0 && (y - b.y as f64).abs() <= 2.0 && (z - (b.z as f64 + 0.5)).abs() <= 3.0
        };
        let problem = |key: &str| Text::tr(format!("block.minecraft.bed.{key}"), vec![]);
        let foot = rel(pos, dir.opposite());
        if !near(pos) && !near(foot) {
            self.action_bar(g, c.eid, problem("too_far_away"));
            return Use::Success;
        }
        let w = g.world_for_mut(c.dim);
        let free = |b: BlockPos| !atomic_data::state_bits::suffocating(w.get_block(b));
        if !free(rel(pos, Dir::Up)) || !free(rel(foot, Dir::Up)) {
            self.action_bar(g, c.eid, problem("obstructed"));
            return Use::Success;
        }
        self.set_respawn(g, c.eid, Some(RespawnConfig::new(c.dim, pos, yaw, false)), true);
        if Self::bright_outside(g) {
            self.action_bar(g, c.eid, problem("no_sleep"));
            return Use::Success;
        }
        if !creative {
            let (bx, by, bz) = (pos.x as f64 + 0.5, pos.y as f64, pos.z as f64 + 0.5);
            let unsafe_mob = g.mobs.iter().any(|m| {
                m.dimension == c.dim
                    && m.health > 0.0
                    && (m.x - bx).abs() < 8.0 + 0.3
                    && m.y < by + 5.0
                    && m.y + 1.0 > by - 5.0
                    && (m.z - bz).abs() < 8.0 + 0.3
                    && prevents_rest(m)
            });
            if unsafe_mob {
                self.action_bar(g, c.eid, problem("not_safe"));
                return Use::Success;
            }
        }
        // LivingEntity.startSleeping
        self.set_state(g, c.dim, interner, pos, with(st, "occupied", "true"), 3);
        if let Some(p) = g.players.get_mut(&c.eid) {
            p.riding_vehicle = None;
            p.x = pos.x as f64 + 0.5;
            p.y = pos.y as f64 + 0.6875;
            p.z = pos.z as f64 + 0.5;
            p.pose = 2;
            p.sleep = Sleep { bed: Some(pos), counter: 0 };
        }
        if g.gamerules.get_int(super::gamerules::rule::PLAYERS_SLEEPING_PERCENTAGE) > 100 {
            self.action_bar(g, c.eid, Text::tr("sleep.not_possible", vec![]));
        }
        self.update_sleeping_players(g);
        Use::Success
    }

    fn explode_bed(&self, g: &mut TenantInner, dim: Dimension, pos: BlockPos, st: u16, interner: &SectionInterner) {
        self.set_state(g, dim, interner, pos, blocks::AIR, 3);
        let foot = rel(pos, facing(st).opposite());
        if name_of(g.world_for_mut(dim).get_block(foot)) == name_of(st) {
            self.set_state(g, dim, interner, foot, blocks::AIR, 3);
        }
        self.respawn_point_explosion(g, dim, pos, interner);
    }

    fn respawn_point_explosion(&self, g: &mut TenantInner, dim: Dimension, pos: BlockPos, interner: &SectionInterner) {
        let at = (pos.x as f64 + 0.5, pos.y as f64 + 0.5, pos.z as f64 + 0.5);
        self.explode(g, dim, at, Blast { fire: true, ..Blast::new(5.0, Interaction::Block) }, interner);
    }

    /// `RespawnAnchorBlock.useWithoutItem`.
    pub(crate) fn use_respawn_anchor(&self, g: &mut TenantInner, c: &Click, st: u16, interner: &SectionInterner) -> Use {
        if prop(st, "charges") == Some("0") {
            return Use::Pass;
        }
        if c.dim != Dimension::TheNether {
            self.set_state(g, c.dim, interner, c.pos, blocks::AIR, 3);
            self.respawn_point_explosion(g, c.dim, c.pos, interner);
            return Use::Success;
        }
        let new = RespawnConfig::new(c.dim, c.pos, 0.0, false);
        if g.players.get(&c.eid).is_some_and(|p| p.respawn.is_some_and(|r| r.same_position(&new))) {
            return Use::Consume;
        }
        self.set_respawn(g, c.eid, Some(new), true);
        let at = (c.pos.x as f64 + 0.5, c.pos.y as f64 + 0.5, c.pos.z as f64 + 0.5);
        g.play_sound(c.dim, at, "block.respawn_anchor.set_spawn", crate::tenant::SOUND_BLOCKS, 1.0, 1.0, None, self.compression);
        Use::Success
    }

    /// `ServerLevel.updateSleepingPlayerList` and the announcement in the action bar.
    pub(crate) fn update_sleeping_players(&self, g: &mut TenantInner) {
        let old = g.sleep_status;
        let mut now = SleepStatus::default();
        for p in g.players.values().filter(|p| p.dimension == Dimension::Overworld && p.gamemode != 3) {
            now.active += 1;
            now.sleeping += p.sleep.bed.is_some() as i32;
        }
        g.sleep_status = now;
        let changed = (old.active, old.sleeping) != (now.active, now.sleeping);
        let pct = g.gamerules.get_int(super::gamerules::rule::PLAYERS_SLEEPING_PERCENTAGE);
        if now.sleeping == 0 || !changed || pct > 100 {
            return;
        }
        let t = if now.sleeping >= now.needed(pct) {
            Text::tr("sleep.skipping_night", vec![])
        } else {
            let n = |v: i32| Text::lit(v.to_string());
            Text::tr("sleep.players_sleeping", vec![n(now.sleeping), n(now.needed(pct))])
        };
        let pkt = encode_system_chat_text(&t, true, self.compression);
        for p in g.players.values().filter(|p| p.dimension == Dimension::Overworld) {
            let _ = p.tx.try_send(pkt.clone());
        }
    }

    /// The sleeping part of `ServerLevel.tick`.
    pub(crate) fn tick_night_skip(&self, g: &mut TenantInner, interner: &SectionInterner) {
        if g.sleep_status.sleeping == 0 {
            return;
        }
        use super::gamerules::rule;
        let need = g.sleep_status.needed(g.gamerules.get_int(rule::PLAYERS_SLEEPING_PERCENTAGE));
        let deep = g.players.values().filter(|p| p.sleep.bed.is_some() && p.sleep.counter >= 100).count() as i32;
        if g.sleep_status.sleeping < need || deep < need.max(1) {
            return;
        }
        if g.gamerules.get_bool(rule::DO_DAYLIGHT_CYCLE) {
            let next = g.meta.time_of_day + 24_000;
            g.meta.time_of_day = next - next % 24_000;
        }
        g.sleep_status.sleeping = 0;
        let ids: Vec<i32> = g.players.values().filter(|p| p.sleep.bed.is_some()).map(|p| p.entity_id).collect();
        for id in ids {
            self.wake_up(g, id, false, false, interner);
        }
        if g.gamerules.get_bool(rule::DO_WEATHER_CYCLE) && g.raining {
            g.raining = false;
            g.thundering = false;
            let comp = self.compression;
            for (ev, v) in [(1u8, 0.0f32), (7, 0.0), (8, 0.0)] {
                let pkt = encode_game_event(ev, v, comp);
                for p in g.players.values() {
                    let _ = p.tx.try_send(pkt.clone());
                }
            }
        }
    }

    /// `Player.tick` for sleepers: the deep sleep counter, waking by daylight or a missing bed.
    pub(crate) fn tick_sleepers(&self, g: &mut TenantInner, interner: &SectionInterner) {
        let mut wake = Vec::new();
        let day = Self::bright_outside(g);
        let TenantInner { players, world, .. } = &mut *g;
        for p in players.values_mut() {
            match p.sleep.bed {
                Some(b) => {
                    p.sleep.counter = (p.sleep.counter + 1).min(100);
                    if day {
                        wake.push((p.entity_id, false));
                    } else if !is_bed(world.get_block(b)) {
                        wake.push((p.entity_id, true));
                    }
                }
                None if p.sleep.counter > 0 => {
                    p.sleep.counter += 1;
                    if p.sleep.counter >= 110 {
                        p.sleep.counter = 0;
                    }
                }
                None => {}
            }
        }
        for (id, immediately) in wake {
            self.wake_up(g, id, immediately, true, interner);
        }
    }

    /// `ServerPlayer.stopSleepInBed`.
    pub(crate) fn wake_up(&self, g: &mut TenantInner, eid: i32, immediately: bool, update: bool, interner: &SectionInterner) {
        let comp = self.compression;
        let Some((dim, bed, yaw)) = g.players.get(&eid).and_then(|p| Some((p.dimension, p.sleep.bed?, p.yaw))) else { return };
        g.broadcast_dim(dim, build_packet(play_cb::ANIMATE, comp, |w| {
            w.write_varint(eid);
            w.write_u8(2);
        }));
        let st = g.world_for_mut(dim).get_block(bed);
        let mut to = None;
        if is_bed(st) {
            self.set_state(g, dim, interner, bed, with(st, "occupied", "false"), 3);
            let up = [bed.x as f64 + 0.5, bed.y as f64 + 1.1, bed.z as f64 + 0.5];
            let p = bed_stand_up(g.world_for_mut(dim), bed, facing(st), yaw).unwrap_or(up);
            let (dx, dy, dz) = (bed.x as f64 + 0.5 - p[0], bed.y as f64 - p[1], bed.z as f64 + 0.5 - p[2]);
            let len = (dx * dx + dy * dy + dz * dz).sqrt();
            let (dx, dz) = if len < 1.0e-5 { (0.0, 0.0) } else { (dx / len, dz / len) };
            to = Some((p, wrap_degrees(dz.atan2(dx).to_degrees() - 90.0) as f32));
        }
        if let Some(p) = g.players.get_mut(&eid) {
            if let Some((at, yaw)) = to {
                (p.x, p.y, p.z) = (at[0], at[1], at[2]);
                p.yaw = yaw;
                p.pitch = 0.0;
            }
            let (at, rot) = ([p.x, p.y, p.z], (p.yaw, p.pitch));
            p.sleep = Sleep { bed: None, counter: if immediately { 0 } else { 100 } };
            p.pose = 0;
            p.vitals.fall_distance = 0.0;
            super::player_move::send_teleport(p, at, rot, 0, comp);
        }
        if update {
            self.update_sleeping_players(g);
        }
    }

    /// `ServerPlayer.findRespawnPositionAndUseSpawnBlock`: `(dimension, position, yaw, block missing)`.
    fn find_respawn(&self, g: &mut TenantInner, eid: i32, interner: &SectionInterner) -> (Dimension, [f64; 3], f32, bool) {
        let config = g.players.get(&eid).and_then(|p| p.respawn);
        if let Some(c) = config {
            let (dim, pos) = (Dimension::from_u8(c.dim), c.block());
            let w = g.world_for_mut(dim);
            let st = w.get_block(pos);
            let charges: i32 = prop(st, "charges").and_then(|v| v.parse().ok()).unwrap_or(0);
            let toward = |p: [f64; 3]| {
                // RespawnPosAngle.of: looking at the block
                let (dx, dz) = (pos.x as f64 + 0.5 - p[0], pos.z as f64 + 0.5 - p[2]);
                wrap_degrees(dz.atan2(dx).to_degrees() - 90.0) as f32
            };
            if is_instance(st, C::RespawnAnchorBlock) && (c.forced || charges > 0) && dim == Dimension::TheNether {
                if let Some(p) = anchor_stand_up(w, pos) {
                    if !c.forced {
                        self.set_state(g, dim, interner, pos, with(st, "charges", &(charges - 1).to_string()), 3);
                    }
                    return (dim, p, toward(p), false);
                }
            } else if is_bed(st) && dim == Dimension::Overworld {
                if let Some(p) = bed_stand_up(w, pos, facing(st), c.angle) {
                    return (dim, p, toward(p), false);
                }
            } else if c.forced {
                // Block.isPossibleToRespawnInThis: not solid and no liquid
                let ok = |s: u16| !atomic_data::state_bits::legacy_solid(s) && !is_instance(s, C::LiquidBlock);
                if ok(st) && ok(w.get_block(rel(pos, Dir::Up))) {
                    return (dim, [pos.x as f64 + 0.5, pos.y as f64 + 0.1, pos.z as f64 + 0.5], c.angle, false);
                }
            }
        }
        let radius = g.gamerules.get_int(super::gamerules::rule::SPAWN_RADIUS);
        let spawn = g.spawn_point();
        let adventure = g.meta.gamemode == 2;
        let p = adjust_spawn(&mut g.world, spawn, radius, adventure);
        (Dimension::Overworld, [p.x as f64 + 0.5, p.y as f64, p.z as f64 + 0.5], g.spawn_angle(), config.is_some())
    }

    /// `PlayerList.respawn` after a death.
    pub(crate) fn respawn_player(&self, g: &mut TenantInner, eid: i32, interner: &SectionInterner) {
        let comp = self.compression;
        if !g.players.get(&eid).is_some_and(|p| p.vitals.is_dead) {
            return;
        }
        let (dim, at, yaw, missing) = self.find_respawn(g, eid, interner);
        let old_dim = g.players[&eid].dimension;
        g.world_for_mut(dim);
        let gone = encode_remove_entities(&[eid], comp);
        for o in g.players.values().filter(|o| o.entity_id != eid && o.dimension == old_dim) {
            let _ = o.tx.try_send(gone.clone());
        }
        let keep = g.gamerules.get_bool(super::gamerules::rule::KEEP_INVENTORY);
        self.forget_chunks(g, eid);
        let center = ChunkPos::from_block(at[0].floor() as i32, at[2].floor() as i32);
        let Some(p) = g.players.get_mut(&eid) else { return };
        let gone_before = p.vitals.death_time >= 20;
        p.vitals.reset_for_respawn();
        p.vitals.death_time = 0;
        // ServerPlayer.restoreFrom: experience survives death only with keepInventory
        if !keep {
            p.vitals.xp_level = 0;
            p.vitals.xp_progress = 0.0;
            p.vitals.xp_total = 0;
        }
        if missing {
            p.respawn = None;
            let _ = p.tx.try_send(encode_game_event(0, 0.0, comp));
        }
        p.dimension = dim;
        p.combat.clear();
        (p.x, p.y, p.z) = (at[0], at[1], at[2]);
        (p.yaw, p.pitch) = (yaw, 0.0);
        p.pose = 0;
        p.is_gliding = false;
        p.sleep = Sleep::default();
        p.riding_vehicle = None;
        p.client_wait = CLIENT_LOAD_TIMEOUT;
        p.center_chunk = center;
        let vd = p.view_distance;
        let coords: Vec<ChunkPos> =
            (-vd..=vd).flat_map(|dz| (-vd..=vd).map(move |dx| ChunkPos::new(center.x + dx, center.z + dz))).collect();
        p.chunk_sender.pending.clear();
        p.loaded_chunks = coords.iter().copied().collect::<FxHashSet<_>>();
        p.chunk_sender.waiting = coords;
        p.vitals.dirty_xp = false;
        p.sent = Default::default();
        p.moves = p.moves.fresh();
        let sync = super::player_move::teleport_packet(p, at, (yaw, 0.0), 0, comp);
        let p = &g.players[&eid];
        let info = spawn_info(g, dim, p.gamemode, p.prev_gamemode, p.last_death, 0);
        let mut out = vec![
            encode_respawn(&info, 0, comp),
            encode_set_render_distance(vd, comp),
            encode_set_simulation_distance(g.settings.view_distance.clamp(2, 10), comp),
            encode_set_center_chunk(center.x, center.z, comp),
            sync,
            encode_default_spawn_position(g.spawn_point(), g.spawn_angle(), comp),
            encode_change_difficulty(g.settings.difficulty, false, comp),
            encode_set_experience(p.vitals.xp_progress, p.vitals.xp_level, p.vitals.xp_total, comp),
        ];
        out.extend(self.level_info(g));
        out.extend(self.permission_packets(g, p));
        out.extend(self.player_info(g, p, true));
        out.push(encode_player_abilities(ability_flags(p.gamemode, p.flying), 0.05, 0.1, comp));
        for b in out {
            let _ = p.tx.try_send(b);
        }
        let shown = player_spawn_packets(p, comp);
        for o in g.players.values().filter(|o| o.entity_id != eid && o.dimension == dim && o.sees(p)) {
            for b in &shown {
                let _ = o.tx.try_send(b.clone());
            }
        }
        if dim != old_dim || gone_before {
            self.show_entities(g, eid);
        }
        g.unpin_unseen();
        self.update_sleeping_players(g);
    }

    /// `PlayerList.sendLevelInfo`
    pub(crate) fn level_info(&self, g: &TenantInner) -> Vec<bytes::Bytes> {
        let comp = self.compression;
        let mut out = vec![
            g.state.border.unwrap_or_default().initialize(comp),
            encode_update_time(
                g.meta.world_age,
                g.meta.time_of_day,
                g.gamerules.get_bool(super::gamerules::rule::DO_DAYLIGHT_CYCLE),
                comp,
            ),
            encode_default_spawn_position(g.spawn_point(), g.spawn_angle(), comp),
        ];
        if g.raining {
            out.push(encode_game_event(1, 0.0, comp));
            out.push(encode_game_event(7, 1.0, comp));
            out.push(encode_game_event(8, g.thundering as u8 as f32, comp));
        }
        out.push(self.assets.game_event_start_chunks.clone());
        // ServerTickRateManager.updateJoiningPlayer
        out.push(encode_ticking_state(g.tick_rate.tickrate, g.tick_rate.frozen, comp));
        out.push(encode_ticking_step(g.tick_rate.frozen_ticks_to_run, comp));
        out
    }

    /// `PlayerList.sendPlayerPermissionLevel`
    pub(crate) fn permission_packets(&self, g: &TenantInner, p: &crate::tenant::ConnectedPlayer) -> [bytes::Bytes; 2] {
        let op = g.is_op(&p.username);
        [encode_entity_event(p.entity_id, if op { 28 } else { 24 }, self.compression), self.assets.commands(op)]
    }

    /// `PlayerList.sendAllPlayerInfo` and the active effects.
    pub(crate) fn player_info(&self, g: &TenantInner, p: &crate::tenant::ConnectedPlayer, all: bool) -> Vec<bytes::Bytes> {
        use super::gamerules::rule;
        let comp = self.compression;
        let inv = &p.inventory;
        let mut out = vec![encode_container_set_content(0, inv.state_id, &inv.slots, inv.cursor, comp)];
        out.extend(super::player_sync::own_data(p, all, comp));
        out.push(encode_set_held_slot(p.held_slot as i8, comp));
        let reduced = g.gamerules.get_bool(rule::REDUCED_DEBUG_INFO);
        out.push(encode_entity_event(p.entity_id, if reduced { 22 } else { 23 }, comp));
        out.push(encode_game_event(11, g.gamerules.get_bool(rule::DO_IMMEDIATE_RESPAWN) as u8 as f32, comp));
        out.extend(p.vitals.effects.list.iter().map(|e| crate::combat::EffectSyncEvent::Add(*e).packet(p.entity_id, comp)));
        out
    }

    /// The client loses every chunk it has (`ChunkMap.updatePlayerStatus` on removal).
    pub(crate) fn forget_chunks(&self, g: &mut TenantInner, eid: i32) {
        let Some(p) = g.players.get_mut(&eid) else { return };
        for c in std::mem::take(&mut p.loaded_chunks) {
            if !p.chunk_sender.drop_chunk(c) {
                let _ = p.tx.try_send(encode_unload_chunk(c.x, c.z, self.compression));
            }
        }
    }

    /// `LivingEntity.tickDeath` of players, their sounds of levelling up along the way.
    pub(crate) fn tick_deaths(&self, g: &mut TenantInner) {
        let comp = self.compression;
        let mut gone = Vec::new();
        let mut levels = Vec::new();
        for p in g.players.values_mut() {
            levels.extend(p.vitals.level_up_volume.take().map(|v| (p.entity_id, v)));
            if p.vitals.is_dead && p.vitals.death_time < 20 {
                p.vitals.death_time += 1;
                if p.vitals.death_time == 20 {
                    gone.push((p.entity_id, p.dimension));
                }
            }
        }
        for (eid, v) in levels {
            self.player_sound(g, eid, "entity.player.levelup", 7, v, 1.0, false);
        }
        for (eid, dim) in gone {
            g.broadcast_dim(dim, encode_entity_event(eid, 60, comp));
            let me = &g.players[&eid];
            // The body leaves the world, and with it everything its client was tracking.
            let mut lost: Vec<i32> = g.players.values().filter(|o| o.entity_id != eid && o.dimension == dim && me.sees(o)).map(|o| o.entity_id).collect();
            lost.extend(g.mobs.iter().filter(|m| m.dimension == dim).map(|m| m.entity_id));
            lost.extend(g.dropped_items.iter().filter(|i| i.dimension == dim).map(|i| i.entity_id));
            if !lost.is_empty() {
                let _ = me.tx.try_send(encode_remove_entities(&lost, comp));
            }
            let bye = encode_remove_entities(&[eid], comp);
            for o in g.players.values().filter(|o| o.entity_id != eid && o.dimension == dim) {
                let _ = o.tx.try_send(bye.clone());
            }
        }
    }

    /// Spawn packets of everything in the dimension a player just entered.
    pub(crate) fn entity_packets(&self, g: &TenantInner, eid: i32) -> Vec<bytes::Bytes> {
        let comp = self.compression;
        let Some(me) = g.players.get(&eid) else { return Vec::new() };
        let mut out = Vec::new();
        for o in g.players.values().filter(|o| o.entity_id != eid && o.dimension == me.dimension && me.sees(o)) {
            out.extend(player_spawn_packets(o, comp));
        }
        for m in g.mobs.iter().filter(|m| m.dimension == me.dimension) {
            out.extend(self.mob_spawn_packets(m));
        }
        for i in g.dropped_items.iter().filter(|i| i.dimension == me.dimension) {
            let t = atomic_protocol::ITEM_ENTITY_TYPE_ID;
            out.push(encode_spawn_entity(i.entity_id, i.uuid, t, i.x, i.y, i.z, 0.0, 0.0, comp));
            out.push(encode_item_entity_metadata(i.entity_id, i.item, comp));
        }
        out
    }

    /// Show a player everything in the dimension it just entered.
    pub(crate) fn show_entities(&self, g: &TenantInner, eid: i32) {
        if let Some(me) = g.players.get(&eid) {
            for b in self.entity_packets(g, eid) {
                let _ = me.tx.try_send(b);
            }
        }
    }

    /// `handleAcceptPlayerLoad`.
    pub fn handle_player_loaded(&self, eid: i32) {
        if let Some(p) = self.inner.lock().players.get_mut(&eid) {
            p.client_wait = 0;
        }
    }

    /// `player.hasClientLoaded() && !player.isImmobile()`: whether to act on its packets.
    pub fn can_act(&self, eid: i32) -> bool {
        self.inner.lock().players.get(&eid).is_some_and(|p| p.client_wait == 0 && p.sleep.bed.is_none() && !p.vitals.is_dead)
    }
}

/// `Monster.isPreventingPlayerRest`.
fn prevents_rest(m: &crate::mob_ai::WorldMob) -> bool {
    let monster = [
        "blaze", "bogged", "breeze", "cave_spider", "creaking", "creeper", "drowned", "elder_guardian", "endermite", "evoker",
        "giant", "guardian", "husk", "illusioner", "piglin_brute", "pillager", "ravager", "silverfish", "skeleton", "spider",
        "stray", "vex", "vindicator", "warden", "witch", "wither", "wither_skeleton", "zoglin", "zombie", "zombie_villager",
        "piglin", "enderman",
    ];
    let name = atomic_data::entity_def(m.entity_type() as u16).map_or("", |d| d.name);
    // Zombified piglins only while angry at the player.
    monster.contains(&name)
}

fn wrap_degrees(v: f64) -> f64 {
    let f = v % 360.0;
    if f >= 180.0 {
        f - 360.0
    } else if f < -180.0 {
        f + 360.0
    } else {
        f
    }
}

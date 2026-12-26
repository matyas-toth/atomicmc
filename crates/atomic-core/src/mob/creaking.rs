//! The creaking, which only moves while nobody looks, and the heart it belongs to (`Creaking`,
//! `CreakingAi`, `CreakingHeartBlockEntity`).

use super::brain::{beh, bit, move_sink, run_one, Activity, Brain, Mem, Needs, Sensor, Val, B};
use super::goals::COMBAT;
use super::minds::Own;
use super::special::Special;
use super::{Cx, Ent, Rng};
use crate::mob_ai::WorldMob;
use crate::tenant::{TenantInner, TenantRuntime};
use crate::vanilla::damage_data::tag;
use crate::vanilla::entity_state::uuid_from;
use crate::vanilla::nbt::Tag;
use crate::vanilla::player_hurt::Blame;
use atomic_data::block_state::{get_property, with_property};
use atomic_data::state_props::face_sturdy;
use atomic_protocol::packets::encode_entity_event;
use atomic_protocol::types::BlockPos;
use atomic_world::overlay::TenantWorld;
use atomic_world::physics::{block_collisions, clip_blocks};
use atomic_world::sculk::Event;
use atomic_world::vredstone::{rel, tagged, Dir};
use atomic_world::{blocks, Dimension};
use uuid::Uuid;

/// What is only true of creakings.
#[derive(Debug, Clone, Copy, Default)]
pub struct Creak {
    /// `!canMove()`
    pub frozen: bool,
    pub active: bool,
    pub tearing: bool,
    /// Where its heart is
    pub home: Option<BlockPos>,
    /// `invulnerabilityAnimationRemainingTicks`
    pub sway: u8,
    /// `playerStuckCounter`
    pub stuck: u8,
}

/// Behaviors with conditions of their own.
#[derive(Debug, Clone, Copy)]
pub enum Stalk {
    Swim,
    Attack,
    Melee,
    Stop,
}

pub const SENSORS: &[Sensor] = &[Sensor::Living, Sensor::Players];

pub fn state(m: &WorldMob) -> Option<&Creak> {
    match &m.ai.as_deref()?.special {
        Special::Creaking(s) => Some(s),
        _ => None,
    }
}

pub fn state_mut(m: &mut WorldMob) -> Option<&mut Creak> {
    match &mut m.ai.as_deref_mut()?.special {
        Special::Creaking(s) => Some(s),
        _ => None,
    }
}

pub fn frozen(m: &WorldMob) -> bool {
    state(m).is_some_and(|s| s.frozen)
}

/// `isHeartBound`
pub fn bound(m: &WorldMob) -> bool {
    state(m).is_some_and(|s| s.home.is_some())
}

/// `home_pos` as it is saved
pub fn home_of(m: &WorldMob) -> Option<BlockPos> {
    match m.keep.as_ref()?.nbt.as_ref()?.get("home_pos")? {
        Tag::IntArray(p) if p.len() == 3 => Some(BlockPos::new(p[0], p[1], p[2])),
        _ => None,
    }
}

pub fn wants(b: &Stalk) -> (&'static [Mem], &'static [Mem]) {
    use Mem::*;
    match b {
        Stalk::Swim => (&[], &[]),
        Stalk::Attack => (&[], &[Target]),
        Stalk::Melee => (&[Target, Visible], &[AttackCooling]),
        Stalk::Stop => (&[Target], &[]),
    }
}

pub fn fill(br: &mut Brain) {
    let own = |o: Own| beh(B::Own(o));
    br.add(Activity::Core, 0, vec![(0, own(Own::Stalk(Stalk::Swim))), (0, beh(B::LookSink).lasts(45, 90)), (0, move_sink())]);
    br.add(
        Activity::Idle,
        0,
        vec![
            (10, own(Own::Stalk(Stalk::Attack))),
            (11, own(Own::Glance { who: None, wait: 0 })),
            (
                12,
                run_one(vec![
                    (own(Own::Stroll { speed: 0.3, h: 10, v: 7 }), 2),
                    (own(Own::ToLook { speed: 0.3, same: false }), 2),
                    (beh(B::DoNothing).lasts(30, 60), 1),
                ]),
            ),
        ],
    );
    br.add_when(
        Activity::Fight,
        Needs { need: bit(Mem::Target), ..Default::default() },
        vec![(10, own(Own::WalkToTarget(1.0))), (11, own(Own::Stalk(Stalk::Melee))), (12, own(Own::Stalk(Stalk::Stop)))],
    );
}

pub fn after(c: &mut Cx) {
    if frozen(c.m()) {
        c.brm().enter(Activity::Idle);
    } else {
        c.brm().first_valid(&[Activity::Fight, Activity::Idle]);
    }
}

/// `NEAREST_PLAYERS` and `NEAREST_VISIBLE_ATTACKABLE_PLAYERS`
pub fn sense_players(c: &mut Cx) {
    let r = c.follow_range();
    let mut l: Vec<Ent> = c.players().filter(|p| !p.spectator() && c.dist2_to(p) < r * r).collect();
    let p = c.pos();
    l.sort_by(|a, b| a.dist2(p).total_cmp(&b.dist2(p)));
    let target = c.br().who(Mem::Target);
    let mut may = Vec::new();
    for e in &l {
        let mut cond = COMBAT.range(r);
        cond.invisible = target != Some(e.id);
        if c.test(cond, e) {
            may.push(e.id);
        }
    }
    let b = c.brm();
    b.set(Mem::Players, Val::Crowd(l.iter().map(|e| e.id).collect()));
    b.set(Mem::AttackablePlayers, Val::Crowd(may));
}

pub fn shot(c: &mut Cx, s: &mut Stalk) -> Option<bool> {
    Some(match s {
        Stalk::Swim => return None,
        Stalk::Attack => {
            let Some(id) = c.br().crowd(Mem::AttackablePlayers).first().copied().filter(|_| state(c.m()).is_some_and(|s| s.active)) else {
                return Some(false);
            };
            c.brm().set(Mem::Target, Val::Who(id));
            c.brm().erase(Mem::CantReachSince);
            true
        }
        Stalk::Melee => {
            let Some(t) = super::minds::target(c).filter(|_| !frozen(c.m())) else { return Some(false) };
            if !c.in_melee_range(&t) || !c.aware_of(t.id) {
                return Some(false);
            }
            c.brm().look_to(super::brain::Spot::Ent(t.id, true));
            c.swing();
            let id = c.id;
            c.g.to_watchers(id, encode_entity_event(id, 4, c.rt.compression()));
            c.attack(&t);
            if c.alive() {
                c.brm().set_for(Mem::AttackCooling, Val::Yes, 40);
            }
            true
        }
        Stalk::Stop => {
            let Some(id) = c.br().who(Mem::Target) else { return Some(false) };
            let tired = c.br().time(Mem::CantReachSince).is_some_and(|t| c.now as i64 - t > 200);
            if tired || !c.br().crowd(Mem::AttackablePlayers).contains(&id) || !c.ent(id).is_some_and(|e| e.alive) {
                c.brm().erase(Mem::Target);
            }
            true
        }
    })
}

pub fn can_start(c: &mut Cx) -> bool {
    !frozen(c.m()) && super::brain::should_swim(c)
}

/// Blocks one can look through (`getVisualShape`).
fn see_through(st: u16) -> bool {
    let n = atomic_data::block_def_for_state(st).name;
    n == "glass" || n == "tinted_glass" || n == "powder_snow" || n.ends_with("stained_glass") || n.ends_with("copper_grate")
}

/// `Level.clip` with `ClipContext.Block.VISUAL`: the block that is in the way.
pub fn visual_hit(w: &TenantWorld, from: [f64; 3], to: [f64; 3]) -> Option<BlockPos> {
    let d = [to[0] - from[0], to[1] - from[1], to[2] - from[2]];
    let mut at = from;
    for _ in 0..64 {
        let h = clip_blocks(w, at, to)?;
        if !see_through(w.get_block(h.pos)) {
            return Some(h.pos);
        }
        // On behind that block
        let b = [h.pos.x as f64, h.pos.y as f64, h.pos.z as f64];
        let out = (0..3).filter(|k| d[*k] != 0.0).map(|k| (b[k] + (d[k] > 0.0) as i32 as f64 - from[k]) / d[k]).fold(f64::MAX, f64::min) + 1.0e-7;
        if out >= 1.0 {
            return None;
        }
        at = [0, 1, 2].map(|k| from[k] + d[k] * out);
    }
    None
}

fn visible(c: &Cx, from: [f64; 3], to: [f64; 3]) -> bool {
    (0..3).map(|k| (to[k] - from[k]).powi(2)).sum::<f64>() <= 128.0 * 128.0 && visual_hit(c.w(), from, to).is_none()
}

/// `isLookingAtMe(player, 0.5, false, true, ...)`
fn looked_at(c: &Cx, e: &Ent) -> bool {
    let rad = std::f32::consts::PI / 180.0;
    let (yaw, pitch) = (-e.yaw * rad, e.pitch * rad);
    let look = [(super::sin(yaw) * super::cos(pitch)) as f64, -super::sin(pitch) as f64, (super::cos(yaw) * super::cos(pitch)) as f64];
    let (p, eye) = (c.pos(), c.eye_y());
    let scale = c.attr(crate::vanilla::attributes::attr::SCALE);
    let from = [e.x, e.eye_y(), e.z];
    [eye, p[1] + 0.5 * scale, (eye + p[1]) / 2.0].into_iter().any(|y| {
        let d = [p[0] - from[0], y - from[1], p[2] - from[2]];
        let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
        let dot = (look[0] * d[0] + look[1] * d[1] + look[2] * d[2]) / len.max(1.0e-5);
        dot > 0.5 && visible(c, from, [p[0], y, p[2]])
    })
}

/// `checkCanMove`
fn may_move(c: &mut Cx) -> bool {
    let l = c.br().crowd(Mem::Players).to_vec();
    let active = state(c.m()).is_some_and(|s| s.active);
    let mut someone = false;
    for id in l {
        let Some(e) = c.ent(id).filter(|e| e.alive && e.vulnerable_player() && !e.invulnerable && c.difficulty() != 0) else { continue };
        someone = true;
        let pumpkin = c.g.players.get(&id).is_some_and(|p| {
            let s = p.inventory.slots[5];
            !s.is_empty() && crate::vanilla::interact::item_tagged(&s, "gaze_disguise_equipment")
        });
        if active && pumpkin || !looked_at(c, &e) {
            continue;
        }
        if active {
            return false;
        }
        if c.dist2_to(&e) < 144.0 {
            c.brm().set(Mem::Target, Val::Who(id));
            turn(c, true);
            return false;
        }
    }
    if !someone && active {
        c.brm().erase(Mem::Target);
        turn(c, false);
    }
    true
}

/// `activate`, `deactivate`
fn turn(c: &mut Cx, on: bool) {
    let id = c.id;
    c.g.entity_event(Event::EntityAction, id, id);
    let voice = super::sounds::voice_pitch(c);
    c.sound(if on { "entity.creaking.activate" } else { "entity.creaking.deactivate" }, 1.0, voice);
    if let Some(s) = state_mut(c.mm()) {
        s.active = on;
    }
}

/// What it does before anything else in `aiStep`.
pub fn step(c: &mut Cx) {
    let Some(s) = state_mut(c.mm()) else { return };
    s.sway = s.sway.saturating_sub(1);
    let was = s.frozen;
    let now = !may_move(c);
    if now != was {
        let id = c.id;
        c.g.entity_event(Event::EntityAction, id, id);
        if now {
            // stopInPlace
            let a = c.aim();
            a.nav.stop();
            (a.xxa, a.zza, a.speed) = (0.0, 0.0, 0.0);
            c.set_vel([0.0; 3]);
        }
        let voice = super::sounds::voice_pitch(c);
        c.sound(if now { "entity.creaking.freeze" } else { "entity.creaking.unfreeze" }, 1.0, voice);
    }
    if let Some(s) = state_mut(c.mm()) {
        s.frozen = now;
    }
}

/// Whether the heart it belongs to is still there; it dies without.
pub fn lives(c: &mut Cx) -> bool {
    let Some(home) = state(c.m()).and_then(|s| s.home) else { return true };
    let (uuid, dim) = (c.m().uuid, c.dim);
    if c.rt.protector(c.g, dim, home).is_some_and(|i| c.g.mobs[i].uuid == uuid) {
        return true;
    }
    let i = c.i;
    c.rt.fall_apart(c.g, i, 20);
    false
}

/// `playerIsStuckInYou`
fn stuck_with(g: &mut TenantInner, i: usize) -> bool {
    let b = super::mob_ent(&g.mobs[i]).bb();
    let l = super::brain::brain(&g.mobs[i]).map(|b| b.crowd(Mem::Players).to_vec()).unwrap_or_default();
    let eye = |id: &i32| g.players.get(id).map(|p| [p.x, p.y + crate::vanilla::player_move::dims(p).2, p.z]);
    let inside = l.iter().filter_map(eye).any(|e| (0..3).all(|k| e[k] >= b.min[k] && e[k] < b.max[k]));
    let Some(s) = state_mut(&mut g.mobs[i]) else { return false };
    s.stuck = if inside { s.stuck.saturating_add(1) } else { 0 };
    s.stuck > 4
}

/// A heart at work.
#[derive(Debug, Clone, Copy, Default)]
pub struct Heart {
    /// `ticksExisted`
    age: u32,
    ticker: i32,
    emitter: i32,
    target: [f64; 3],
    /// `outputSignal`
    pub signal: u8,
    /// Its creaking has been seen.
    known: bool,
}

/// `Level.isMoonVisible`
fn natural_night(g: &TenantInner, dim: Dimension) -> bool {
    let t = g.meta.time_of_day.rem_euclid(24_000);
    dim == Dimension::Overworld && (12_600..=23_400).contains(&t)
}

fn has_logs(g: &mut TenantInner, dim: Dimension, pos: BlockPos, st: u16) -> bool {
    let axis = get_property(st, "axis").unwrap_or("y");
    let ends = match axis {
        "x" => [Dir::East, Dir::West],
        "z" => [Dir::South, Dir::North],
        _ => [Dir::Up, Dir::Down],
    };
    let w = g.world_for_mut(dim);
    ends.iter().all(|d| {
        let n = w.get_block(rel(pos, *d));
        tagged(n, "pale_oak_logs") && get_property(n, "axis") == Some(axis)
    })
}

impl TenantRuntime {
    /// `getCreakingProtector`: which of the mobs it is.
    pub(crate) fn protector(&self, g: &mut TenantInner, dim: Dimension, pos: BlockPos) -> Option<usize> {
        let uuid = uuid_from(g.block_entity_extra.get(&(dim, pos))?.get("creaking"))?;
        let found = g.mobs.iter().position(|m| m.uuid == uuid && m.dimension == dim && m.def().name == "creaking");
        let h = g.block_entities.hearts.entry((dim, pos)).or_default();
        if found.is_some() {
            h.known = true;
            return found;
        }
        if std::mem::take(&mut h.known) {
            h.age = 0;
        }
        if h.age >= 30 {
            self.forget_protector(g, dim, pos);
        }
        None
    }

    fn forget_protector(&self, g: &mut TenantInner, dim: Dimension, pos: BlockPos) {
        if let Some(e) = g.block_entity_extra.get_mut(&(dim, pos)) {
            e.remove("creaking");
        }
        g.survival_dirty = true;
    }

    fn has_protector(g: &TenantInner, dim: Dimension, pos: BlockPos) -> bool {
        g.block_entity_extra.get(&(dim, pos)).is_some_and(|e| e.get("creaking").is_some())
    }

    /// `CreakingHeartBlockEntity.serverTick`
    pub(crate) fn tick_heart(&self, g: &mut TenantInner, dim: Dimension, pos: BlockPos) {
        let st = g.world_for_mut(dim).get_block(pos);
        if get_property(st, "creaking_heart_state").is_none_or(|s| s == "uprooted") {
            return;
        }
        let interner = self.interner.clone();
        g.block_entities.hearts.entry((dim, pos)).or_default().age += 1;
        let who = self.protector(g, dim, pos);
        let far = |g: &TenantInner, i: usize| {
            let m = &g.mobs[i];
            ((m.x - pos.x as f64 - 0.5).powi(2) + (m.y - pos.y as f64).powi(2) + (m.z - pos.z as f64 - 0.5).powi(2)).sqrt()
        };
        let signal = who.map_or(0, |i| 15 - (far(g, i).clamp(0.0, 32.0) / 32.0 * 15.0).floor() as u8);
        let mut h = g.block_entities.hearts.get(&(dim, pos)).copied().unwrap_or_default();
        if h.signal != signal {
            h.signal = signal;
            g.block_entities.hearts.insert((dim, pos), h);
            self.block_entity_changed_locked(g, dim, pos, &interner);
        }
        if h.emitter > 0 {
            if h.emitter > 50 {
                self.heart_trail(g, dim, pos, 1, true);
                self.heart_trail(g, dim, pos, 1, false);
            }
            if h.emitter % 10 == 0 {
                if let Some(i) = who {
                    h.target = middle(&g.mobs[i]);
                }
                let mid = super::brain::center(pos);
                let f = (0.2f32 + 0.8f32 * (100 - h.emitter) as f32 / 100.0) as f64;
                let at = [0, 1, 2].map(|k| ((mid[k] - h.target[k]) * f + h.target[k]).floor() + 0.5);
                let vol = h.emitter as f32 / 2.0 / 100.0 + 0.5;
                g.play_sound(dim, (at[0], at[1], at[2]), "block.creaking_heart.hurt", 4, vol, 1.0, None, self.compression());
            }
            h.emitter -= 1;
        }
        h.ticker -= 1;
        let due = h.ticker < -1;
        if due {
            h.ticker = 20 + g.world_for_mut(dim).rand_int(5) as i32;
        }
        g.block_entities.hearts.insert((dim, pos), h);
        if !due {
            return;
        }
        // updateCreakingState
        let bound = Self::has_protector(g, dim, pos);
        let to = if !bound && !has_logs(g, dim, pos, st) {
            "uprooted"
        } else if natural_night(g, dim) {
            "awake"
        } else {
            "dormant"
        };
        let ns = with_property(st, "creaking_heart_state", to).unwrap_or(st);
        if ns != st {
            self.set_state(g, dim, &interner, pos, ns, 3);
            if to == "uprooted" {
                return;
            }
        }
        if !bound {
            let spawns = g.gamerules.get_bool(crate::vanilla::gamerules::rule::DO_MOB_SPAWNING);
            let near = |p: &crate::tenant::ConnectedPlayer| {
                let d = (p.x - pos.x as f64).powi(2) + (p.y - pos.y as f64).powi(2) + (p.z - pos.z as f64).powi(2);
                p.dimension == dim && p.gamemode != 3 && d < 32.0 * 32.0
            };
            if to == "awake" && g.settings.difficulty != 0 && spawns && g.players.values().any(near) {
                self.wake_protector(g, dim, pos);
            }
        } else if let Some(i) = who {
            let stays = g.mobs[i].ext.as_ref().is_some_and(|e| e.persistence_required);
            if !natural_night(g, dim) && !stays || far(g, i) > 34.0 || stuck_with(g, i) {
                self.lose_protector(g, dim, pos, None);
            }
        }
    }

    /// `spawnProtector`
    fn wake_protector(&self, g: &mut TenantInner, dim: Dimension, pos: BlockPos) {
        let mut r = Rng(g.world_for_mut(dim).rand_u64());
        let Some(kind) = atomic_data::entity_id_by_name("creaking") else { return };
        for _ in 0..5 {
            let (x, z) = (pos.x + r.int(33) - 16, pos.z + r.int(33) - 16);
            if !g.state.in_border(BlockPos::new(x, pos.y + 8, z)) {
                continue;
            }
            let w = g.world_for_mut(dim);
            let mut above = w.get_block(BlockPos::new(x, pos.y + 8, z));
            // ON_TOP_OF_COLLIDER_NO_LEAVES
            let floor = (pos.y - 9..pos.y + 8).rev().find(|y| {
                let st = w.get_block(BlockPos::new(x, *y, z));
                let ok = atomic_data::collision_boxes(above).is_empty() && !tagged(st, "leaves") && face_sturdy(st, 1);
                above = st;
                ok
            });
            let Some(y) = floor.map(|y| y + 1) else { continue };
            let mut m = WorldMob::new(self.alloc_entity_id(), Uuid::new_v4(), kind, dim, x as f64 + 0.5, y as f64, z as f64 + 0.5);
            m.yaw = r.f32() * 360.0 - 180.0;
            let b = crate::vanilla::dispenser::mob_box(&m);
            let w = g.world_for_mut(dim);
            let wet = (0..3).any(|dy| atomic_data::state_bits::fluid_kind(w.get_block(BlockPos::new(x, y + dy, z))) != 0);
            if wet || !block_collisions(w, &b).is_empty() || !super::spawner::unobstructed(g, &m) {
                continue;
            }
            m.keep_mut().nbt.get_or_insert_with(Default::default).put("home_pos", Tag::IntArray(vec![pos.x, pos.y, pos.z]));
            m.ai = Some(Box::new(super::kinds::create_ai(&m, g.meta.world_age.max(0) as u64)));
            let (uuid, at) = (m.uuid, (m.x, m.y, m.z));
            let id = self.add_mob(g, m);
            g.game_event(dim, Event::EntityPlace, [at.0, at.1, at.2], id, 0);
            g.to_watchers(id, encode_entity_event(id, 60, self.compression()));
            g.block_entity_extra.entry((dim, pos)).or_default().put("creaking", crate::vanilla::entity_nbt::uuid_tag(uuid));
            g.block_entities.hearts.entry((dim, pos)).or_default().known = true;
            g.play_sound(dim, at, "entity.creaking.spawn", 5, 1.0, 1.0, None, self.compression());
            self.sound_at(g, dim, pos, "block.creaking_heart.spawn");
            g.survival_dirty = true;
            return;
        }
    }

    /// `removeProtector`: with somebody to blame it dies slowly.
    pub(crate) fn lose_protector(&self, g: &mut TenantInner, dim: Dimension, pos: BlockPos, by: Option<i32>) {
        if !g.block_entities.hearts.contains_key(&(dim, pos)) && !Self::has_protector(g, dim, pos) {
            return;
        }
        if let Some(i) = self.protector(g, dim, pos) {
            if by.is_none() {
                let m = g.mobs.remove(i);
                self.crumble(g, dim, middle(&m), super::dims(&m));
                g.play_sound(dim, (m.x, m.y, m.z), "entity.creaking.death", 5, 1.0, 1.0, None, self.compression());
            } else {
                let (at, id) = ((g.mobs[i].x, g.mobs[i].y, g.mobs[i].z), g.mobs[i].entity_id);
                if let Some(s) = state_mut(&mut g.mobs[i]) {
                    s.tearing = true;
                }
                g.to_watchers(id, encode_entity_event(id, 3, self.compression()));
                g.play_sound(dim, at, "entity.creaking.death", 5, 1.0, 1.0, None, self.compression());
                g.play_sound(dim, at, "entity.creaking.twitch", 5, 1.0, 1.0, None, self.compression());
                self.fall_apart(g, i, 46);
            }
        }
        self.forget_protector(g, dim, pos);
    }

    /// `tearDown`: what is left of it
    pub(super) fn crumble(&self, g: &mut TenantInner, dim: Dimension, at: [f64; 3], size: (f64, f64, f64)) {
        let d = [size.0 * 0.3, size.1 * 0.3, size.0 * 0.3].map(|v| v as f32);
        let wood = atomic_data::default_state_by_name("pale_oak_wood").unwrap_or(0);
        let heart = atomic_data::default_state_by_name("creaking_heart").and_then(|s| with_property(s, "creaking_heart_state", "awake")).unwrap_or(0);
        for (st, n) in [(wood, 100), (heart, 10)] {
            self.particles(g, dim, ("block_crumble", Some(st as i32)), at, n, d, 0.0);
        }
    }

    /// `setHealth(0)`: it is gone when its time is over, without having been killed.
    fn fall_apart(&self, g: &mut TenantInner, i: usize, ticks: u64) {
        g.mobs[i].health = 0.0;
        let dead = g.mobs.remove(i);
        let news = super::meta::unsent(&dead);
        if !news.is_empty() {
            g.to_watchers(dead.entity_id, super::meta::data_packet(dead.entity_id, &news, &dead, self.compression()));
        }
        let (w, h, _) = super::dims(&dead);
        g.dying.push(super::life::Dying {
            id: dead.entity_id,
            kind: dead.entity_type_id,
            dim: dead.dimension,
            until: g.meta.world_age.max(0) as u64 + ticks,
            at: [dead.x, dead.y, dead.z],
            size: (w, h),
            wills: if ticks > 20 { super::life::CRUMBLES } else { 0 },
        });
    }

    /// `Creaking.hurtServer`: `None` when it is like any other.
    pub(super) fn sway(&self, g: &mut TenantInner, i: usize, tags: u64, from: &Blame) -> Option<bool> {
        let home = state(&g.mobs[i])?.home?;
        if tags & tag::BYPASSES_INVULNERABILITY != 0 {
            return None;
        }
        let m = &g.mobs[i];
        let busy = state(m).is_some_and(|s| s.sway > 0) || m.health <= 0.0 || m.ext.as_ref().is_some_and(|e| e.invulnerable);
        let player = from.by.filter(|b| g.players.contains_key(b));
        let real = from.direct.is_some_and(|d| g.players.contains_key(&d) || super::index_of(g, d).is_some() || g.arrows.iter().any(|a| a.entity_id == d));
        if busy || !real && player.is_none() {
            return Some(false);
        }
        let (id, uuid, dim, at) = (m.entity_id, m.uuid, m.dimension, (m.x, m.y, m.z));
        if let Some(s) = state_mut(&mut g.mobs[i]) {
            s.sway = 8;
        }
        g.to_watchers(id, encode_entity_event(id, 66, self.compression()));
        g.entity_event(Event::EntityAction, id, id);
        if self.protector(g, dim, home).is_some_and(|p| g.mobs[p].uuid == uuid) {
            if player.is_some() {
                self.heart_hurt(g, dim, home, middle(&g.mobs[i]));
            }
            let pitch = {
                let w = g.world_for_mut(dim);
                (w.rand_f32() - w.rand_f32()) * 0.2 + 1.0
            };
            g.play_sound(dim, at, "entity.creaking.sway", 5, 1.0, pitch, None, self.compression());
        }
        Some(true)
    }

    /// `creakingHurt`
    fn heart_hurt(&self, g: &mut TenantInner, dim: Dimension, pos: BlockPos, target: [f64; 3]) {
        if g.block_entities.hearts.get(&(dim, pos)).is_some_and(|h| h.emitter > 0) {
            return;
        }
        self.heart_trail(g, dim, pos, 20, false);
        let st = g.world_for_mut(dim).get_block(pos);
        if get_property(st, "creaking_heart_state") == Some("awake") {
            for _ in 0..2 + g.world_for_mut(dim).rand_int(2) {
                if let Some(p) = self.spread_resin(g, dim, pos) {
                    self.sound_at(g, dim, p, "block.resin.place");
                    g.block_event(dim, Event::BlockPlace, p, -1);
                }
            }
        }
        let h = g.block_entities.hearts.entry((dim, pos)).or_default();
        (h.emitter, h.target) = (100, target);
    }

    /// `spreadResin`: on a pale log near the heart, by breadth first search.
    fn spread_resin(&self, g: &mut TenantInner, dim: Dimension, from: BlockPos) -> Option<BlockPos> {
        let mut r = Rng(g.world_for_mut(dim).rand_u64());
        let mut shuffled = || {
            let mut l = Dir::ALL;
            for i in (1..l.len()).rev() {
                l.swap(i, r.int(i as i32 + 1) as usize);
            }
            l
        };
        let mut seen = vec![from];
        let mut queue = std::collections::VecDeque::from([(from, 0)]);
        let mut visited = 0;
        while let Some((p, depth)) = queue.pop_front() {
            let w = g.world_for_mut(dim);
            if tagged(w.get_block(p), "pale_oak_logs") {
                for d in shuffled() {
                    let q = rel(p, d);
                    let st = w.get_block(q);
                    let clump = atomic_data::default_state_by_name("resin_clump")?;
                    let base = if blocks::is_air(st) {
                        clump
                    } else if atomic_data::block_def_for_state(st).name == "water" && get_property(st, "level") == Some("0") {
                        with_property(clump, "waterlogged", "true").unwrap_or(clump)
                    } else {
                        st
                    };
                    let face = d.opposite().name();
                    if atomic_data::block_def_for_state(base).name == "resin_clump" && get_property(base, face) != Some("true") {
                        let interner = self.interner.clone();
                        self.set_state(g, dim, &interner, q, with_property(base, face, "true").unwrap_or(base), 3);
                        return Some(q);
                    }
                }
            }
            visited += 1;
            if visited >= 64 {
                return None;
            }
            if depth < 2 {
                for d in shuffled() {
                    let q = rel(p, d);
                    if tagged(w.get_block(q), "pale_oak_logs") && !seen.contains(&q) {
                        seen.push(q);
                        queue.push_back((q, depth + 1));
                    }
                }
            }
        }
        None
    }

    /// A `TrailParticleOption` from one place to another
    fn trail(&self, g: &TenantInner, dim: Dimension, from: [f64; 3], to: [f64; 3], color: i32, ticks: i32) {
        use atomic_protocol::ids::play_cb;
        let id = crate::vanilla::cmd_admin::particle_id("trail").unwrap_or(0);
        let pkt = atomic_protocol::types::build_packet(play_cb::LEVEL_PARTICLES, self.compression(), |w| {
            w.write_bool(true);
            w.write_bool(true);
            from.iter().for_each(|v| w.write_f64(*v));
            (0..4).for_each(|_| w.write_f32(0.0));
            w.write_i32(1);
            w.write_varint(id);
            to.iter().for_each(|v| w.write_f64(*v));
            w.write_i32(color);
            w.write_varint(ticks);
        });
        for p in g.players.values().filter(|p| p.dimension == dim && (p.x - from[0]).powi(2) + (p.y - from[1]).powi(2) + (p.z - from[2]).powi(2) < 512.0 * 512.0) {
            let _ = p.tx.try_send(pkt.clone());
        }
    }

    /// `emitParticles`
    fn heart_trail(&self, g: &mut TenantInner, dim: Dimension, pos: BlockPos, count: i32, back: bool) {
        let Some(i) = self.protector(g, dim, pos) else { return };
        let b = super::mob_ent(&g.mobs[i]).bb();
        let mut r = Rng(g.world_for_mut(dim).rand_u64());
        for _ in 0..count {
            let mut from = [0, 1, 2].map(|k| b.min[k] + r.f64() * (b.max[k] - b.min[k]));
            let mut to = [pos.x, pos.y, pos.z].map(|v| v as f64 + r.f64());
            if back {
                std::mem::swap(&mut from, &mut to);
            }
            let color = if back { 16_545_810 } else { 6_250_335 };
            self.trail(g, dim, from, to, color, 10 + r.int(40));
        }
    }
}

fn middle(m: &WorldMob) -> [f64; 3] {
    [m.x, m.y + super::dims(m).1 / 2.0, m.z]
}

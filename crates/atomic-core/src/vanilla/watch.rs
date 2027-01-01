//! Movements that Paper lets through although no player can make them: flying and speeding by a client
//! that stays below its limits. The server only measures them, and only while a plugin listens to
//! `ImpossibleMove`. What becomes of them is up to the plugin.
//!
//! A client tells where it goes once per tick, so each movement follows from the one before: what is
//! left of its speed after friction and gravity, and what keys can add to it. The distance beyond that
//! adds up. Honest players come out a little over it now and then, for reasons the server does not
//! see, and it is forgotten.

use super::attributes::{self as at, attr, AttrHolder};
use super::living::{player_attribute, player_attributes};
use super::player_move::{bb, now_ticks, on_pos, send_teleport};
use super::riding;
use super::traits::consumable;
use super::use_item::name_of;
use crate::combat::effect_id;
use crate::plugins::listens;
use crate::tenant::{ConnectedPlayer, TenantInner, TenantRuntime};
use atomic_plugin_api::{EventKind, Impossible, Phase};
use atomic_protocol::types::BlockPos;
use atomic_world::overlay::TenantWorld;
use atomic_world::physics::{block_collisions, fluid_push, Aabb};
use atomic_world::vredstone::tagged;
use atomic_data::state_bits;

/// Blocks a movement in order takes off the distance that added up.
const FORGIVEN: f64 = 0.02;
/// More than this does not add up, so that whoever is let through is in order again some day
const MOST: f64 = 100.0;
/// How long a client may take to do what the server told it, in ticks.
const PUSHED_FOR: i64 = 40;
/// What one movement counts, and the time for one. The latter is a little more, because no two clocks agree.
const ONE: i64 = 100;
const TICK: i64 = 101;
/// How far a client may be ahead of time, and what it may catch up on after a break.
const AHEAD: i64 = 10 * ONE;
const BEHIND: i64 = -60 * ONE;
/// Blocks it is still off, at most, once it was put back
const LEFT: f64 = 0.25;
/// What slows it: the ground or air, water, lava. Where it is hard to tell, there are several.
const DRY: u8 = 1;
const WATER: u8 = 2;
const LAVA: u8 = 4;

/// What is known about how a player moves.
#[derive(Debug, Clone, Copy, Default)]
pub struct Watch {
    /// The movement before, if there was one, and when it came
    last: Option<[f64; 3]>,
    at: i64,
    /// Whether it began on the ground, and how slippery that is
    ground: bool,
    slip: f64,
    /// Where it last stood, swam, climbed or glided in order
    safe: Option<[f64; 3]>,
    /// Blocks it is off
    off: f64,
    /// How far it is ahead of time
    ahead: i64,
    /// What the server pushed it with, and until when that counts
    push: [f64; 2],
    push_until: i64,
    /// How fast it fell when it was stopped last, which is what slime and beds give back
    fell: f64,
    /// Blocks it fell that it made the server forget by saying that it stood, and when it last did
    hidden: f64,
    hid: i64,
    /// Since when it uses the item in its hand, and for how many ticks of its own
    uses: Option<u64>,
    used: i64,
    /// For how many movements it has been sneaking
    sneaks: u8,
    /// Whether it was in a cobweb or bush, and until when it may not know of one that somebody put there
    stuck: bool,
    unaware: i64,
    /// Whether it was in water or lava
    soaked: bool,
    /// Whether it sprinted, and whether it may still do so although the server stopped it: a client that
    /// hits somebody goes on at once if the key is down, and does not tell
    ran: bool,
    pub sprints_on: bool,
    /// Until when Dolphin's Grace and Depth Strider help it, which the client hears of later, and the latter's strength
    graceful: i64,
    strides: f64,
    strides_until: i64,
}

/// What makes it slower than it could be: how much it counts what keys do, how much of its speed is
/// left on what it stands on, and how much of a movement what it is stuck in lets through.
#[derive(Clone, Copy)]
struct Slow {
    item: bool,
    sneaks: f64,
    ground: f64,
    stuck: [f64; 2],
}

impl Slow {
    const NOT: Self = Self { item: false, sneaks: 1.0, ground: 1.0, stuck: [1.0; 2] };
}

impl Watch {
    /// The server makes the client move that fast.
    pub fn pushed(&mut self, v: [f64; 3]) {
        let now = now_ticks();
        if now > self.push_until {
            self.push = [0.0; 2];
        }
        self.push = [self.push[0] + (v[0] * v[0] + v[2] * v[2]).sqrt(), self.push[1] + v[1].max(0.0)];
        self.push_until = now + PUSHED_FOR;
    }

    /// A piston throws it off with slime, which the client works out by itself. Half a block comes on top.
    pub fn flung(&mut self, to: [f64; 3]) {
        self.pushed(to.map(|v| v * 1.51));
    }

    /// It made use of a push, which only counts once.
    fn spend(&mut self, flat: f64, up: f64) {
        self.push = [(self.push[0] - flat).max(0.0), (self.push[1] - up.max(0.01)).max(0.0)];
        if self.push[0] < 0.01 && self.push[1] < 0.01 {
            self.push_until = 0;
        }
    }

    /// Adds up how far it is beyond what it can do.
    fn count(&mut self, off: f64) {
        self.off = if off > 0.0 { (self.off + off).min(MOST) } else { (self.off - FORGIVEN).max(0.0) };
    }

    /// It is somewhere else now, or moves in another way: what comes next has nothing before it.
    pub fn forget(&mut self) {
        self.last = None;
        self.safe = None;
    }

    /// It is told where it is, and answers with one movement more than it would make.
    pub fn told(&mut self) {
        self.ahead -= ONE;
    }

    /// It goes back, and gets a chance: what it did until it hears of that must not hold it for longer.
    fn put_back(&mut self) {
        self.last = None;
        self.off = (self.off / 2.0).min(LEFT);
        self.ahead = self.ahead.min(AHEAD / 2);
        self.told();
    }

    /// Counts a movement; whether there were more than time has passed for.
    fn hurries(&mut self, now: i64) -> bool {
        let passed = if self.at == 0 { 0 } else { now - self.at };
        self.ahead = (self.ahead - passed * TICK).max(BEHIND) + ONE;
        self.at = now;
        self.ahead > AHEAD
    }
}

/// How far `d` is beyond where something with the speed `v` can slow down to.
fn beyond(d: [f64; 3], v: [f64; 3], keeps: f64) -> f64 {
    let off = |k: usize| {
        let to = v[k] * keeps;
        d[k] - d[k].clamp(to.min(0.0), to.max(0.0))
    };
    (off(0).powi(2) + off(2).powi(2)).sqrt()
}

/// Whether something carries what stands there.
fn stands(w: &TenantWorld, b: &Aabb) -> bool {
    // Whoever is close to a wall reaches into it by less than the game counts.
    let near = b.deflate(1.0e-6);
    let under = Aabb { min: [near.min[0], b.min[1] - 0.01, near.min[2]], max: [near.max[0], b.min[1] + 1.0e-4, near.max[2]] };
    !block_collisions(w, &under).is_empty()
}

/// The blocks a box is in, with some room around it.
fn within<'a>(w: &'a TenantWorld, b: &Aabb, room: f64) -> impl Iterator<Item = (BlockPos, u16)> + 'a {
    let [x, y, z] = [0, 1, 2].map(|k| (b.min[k] - room).floor() as i32..=(b.max[k] + room).floor() as i32);
    x.flat_map(move |x| {
        let z = z.clone();
        y.clone().flat_map(move |y| z.clone().map(move |z| BlockPos::new(x, y, z)))
    })
    .map(|q| (q, w.get_block(q)))
}

fn touches(b: &Aabb, q: BlockPos) -> bool {
    [q.x, q.y, q.z].into_iter().enumerate().all(|(k, v)| b.min[k] < f64::from(v) + 1.0 && b.max[k] > f64::from(v))
}

fn name(st: u16) -> &'static str {
    atomic_data::block_def_for_state(st).name
}

/// What carries a player although its shape does not tell, because it only does from above.
fn bears(w: &TenantWorld, b: &Aabb, boots: bool) -> bool {
    let under = Aabb { min: [b.min[0], b.min[1] - 0.01, b.min[2]], max: [b.max[0], b.min[1], b.max[2]] };
    within(w, &under, 0.0).any(|(_, st)| match name(st) {
        "scaffolding" => true,
        "powder_snow" => boots,
        _ => false,
    })
}

/// Whether its boots carry it over powder snow.
fn soft_boots(p: &ConnectedPlayer) -> bool {
    let boots = p.inventory.slots[8];
    !boots.is_empty() && atomic_data::item_def(boots.item_id as u16).name == "leather_boots"
}

/// Pistons and shulker boxes near, which push. The client may be late to tell of it.
fn shoves(w: &TenantWorld, b: &Aabb) -> bool {
    let near = Aabb { min: [b.min[0], b.min[1] - 1.0, b.min[2]], max: b.max };
    within(w, &near, 0.5).any(|(_, st)| tagged(st, "shulker_boxes") || name(st).contains("piston"))
}

/// Water or lava that it touches.
fn wet(w: &TenantWorld, b: &Aabb) -> bool {
    [true, false].iter().any(|&water| fluid_push(w, b, &mut [0.0; 3], water, 0.0, false, true).touching)
}

/// Water or lava in the block its feet are in.
fn soaks(w: &TenantWorld, at: [f64; 3]) -> bool {
    let [x, y, z] = at.map(|v| v.floor() as i32);
    state_bits::fluid_kind(w.get_block(BlockPos::new(x, y, z))) != 0
}

/// What slows somebody there. Whoever only just touches water may see that differently.
fn media(w: &TenantWorld, b: &Aabb) -> u8 {
    let core = Aabb { min: [b.min[0] + 0.05, b.min[1] + 0.05, b.min[2] + 0.05], max: [b.max[0] - 0.05, b.max[1], b.max[2] - 0.05] };
    let touches = |b: &Aabb, water| fluid_push(w, b, &mut [0.0; 3], water, 0.0, false, true).touching;
    if touches(&core, true) {
        return WATER;
    }
    let lava = if touches(&core, false) {
        LAVA
    } else if touches(b, false) {
        LAVA | DRY
    } else {
        DRY
    };
    lava | if touches(b, true) { WATER } else { 0 }
}

/// `LivingEntity.onClimbable`, which only looks at the block the feet are in.
fn climbs(w: &TenantWorld, at: [f64; 3]) -> bool {
    let [x, y, z] = at.map(|v| v.floor() as i32);
    let st = w.get_block(BlockPos::new(x, y, z));
    tagged(st, "climbable") || tagged(st, "trapdoors") && name(w.get_block(BlockPos::new(x, y - 1, z))) == "ladder"
}

/// How fast blocks let something go up that is in `b`, or how slowly they let it sink, if they do either.
fn lifts(w: &TenantWorld, b: &Aabb, at: [f64; 3]) -> Option<f64> {
    let honey = within(w, b, 0.1).any(|(_, st)| name(st) == "honey_block").then_some(0.0);
    let inside = within(w, b, 0.0).filter_map(|(_, st)| match name(st) {
        "powder_snow" => Some(0.65),
        "cobweb" | "sweet_berry_bush" => Some(0.0),
        _ => None,
    });
    inside.chain(honey).chain(climbs(w, at).then_some(0.2)).max_by(f64::total_cmp)
}

/// How much of its speed the ground leaves to a player. Only if it is in the middle of it, because the client may see
/// it differently at the edge.
fn slows(w: &TenantWorld, at: [f64; 3], below: &str, steady: bool) -> f64 {
    let block = |y: f64| name(w.get_block(BlockPos::new(at[0].floor() as i32, y.floor() as i32, at[2].floor() as i32)));
    match below {
        "soul_sand" | "honey_block" if block(at[1] - 0.500_001) == below && matches!(block(at[1]), "air" | "soul_sand" | "honey_block") => 0.4,
        "slime_block" if steady && block(at[1] - 0.2) == below => 0.4,
        _ => 1.0,
    }
}

/// How much of a movement cobwebs and bushes let through, to the side and down.
fn sticks(st: u16) -> Option<[f64; 2]> {
    match name(st) {
        "cobweb" => Some([0.25, 0.05]),
        "sweet_berry_bush" => Some([0.8, 0.75]),
        _ => None,
    }
}

/// How high something gets that goes up that fast.
fn height(v: f64) -> f64 {
    v.max(0.0).powi(2) / 0.16
}

/// Whether there is a wall next to it.
fn beside(w: &TenantWorld, b: &Aabb) -> bool {
    let near = Aabb { min: [b.min[0] - 0.05, b.min[1] + 0.01, b.min[2] - 0.05], max: [b.max[0] + 0.05, b.max[1], b.max[2] + 0.05] };
    !block_collisions(w, &near).is_empty()
}

/// Entities near that one can stand on, and whether there are any that push.
fn odd_entities(g: &TenantInner, eid: i32, p: &ConnectedPlayer) -> (bool, bool) {
    let near = |dim, x: f64, y: f64, z: f64, r: f64| dim == p.dimension && (x - p.x).abs() < r && (y - p.y).abs() < r + 3.0 && (z - p.z).abs() < r;
    let carries = g.vehicles.iter().any(|v| near(v.dimension, v.x, v.y, v.z, 2.0))
        || g.mobs.iter().any(|m| match m.def().name {
            "happy_ghast" => near(m.dimension, m.x, m.y, m.z, 5.0),
            "shulker" => near(m.dimension, m.x, m.y, m.z, 2.0),
            _ => false,
        });
    let pushes = carries
        || g.mobs.iter().any(|m| near(m.dimension, m.x, m.y, m.z, 1.5))
        || g.players.values().any(|o| o.entity_id != eid && near(o.dimension, o.x, o.y, o.z, 1.0));
    (carries, pushes)
}

impl TenantRuntime {
    /// Nobody listens, so what was last seen is old when somebody does again. However long a client
    /// is silent in between, its next movement does follow from the one before.
    fn unwatched(g: &mut TenantInner, eid: i32) {
        if let Some(p) = g.players.get_mut(&eid).filter(|p| p.moves.watch.last.is_some()) {
            p.moves.watch = Watch::default();
        }
    }

    /// Whether a player may move from where it is to `to`, which plugins decide when it cannot have
    /// done so. If not, it is sent back to where it last was in order.
    pub(super) fn believes(&self, g: &mut TenantInner, eid: i32, to: [f64; 3]) -> bool {
        if !listens(g, EventKind::ImpossibleMove, Phase::Before) {
            Self::unwatched(g, eid);
            return true;
        }
        let Some(p) = g.players.get(&eid) else { return true };
        let from = [p.x, p.y, p.z];
        let d = [0, 1, 2].map(|k| to[k] - from[k]);
        let now = now_ticks();
        let mut s = p.moves.watch;
        let gap = now - s.at;
        let hurries = s.hurries(now);
        let Some(w) = g.world_for(p.dimension) else { return true };
        let old = bb(p);
        let new = old.moved(d);
        let soaked = soaks(w, from);
        let is_sprinting = p.vitals.is_sprinting || s.sprints_on;
        let free = matches!(p.gamemode, 1 | 3) || p.sleep.bed.is_some() || p.vitals.is_dead || p.moves.spin.is_some();
        let (mut stood, mut lands) = (stands(w, &old), stands(w, &new));
        let below = on_pos(w, &old, from, true, 0.500_001f32 as f64);
        let below = atomic_data::block_def_for_state(w.get_block(below));
        let slip = below.slipperiness as f64;
        if p.use_item_start_tick != s.uses {
            (s.uses, s.used) = (p.use_item_start_tick, 0);
        } else {
            s.used += gap.max(1);
        }
        s.sneaks = if p.vitals.is_sneaking { s.sneaks.saturating_add(1) } else { 0 };
        let mut off = 0.0;
        let mut what = Impossible::Hovers;
        if let Some(last) = s.last.filter(|_| !free) {
            let back = last.map(|v| -v);
            // When the client has heard of what is so now
            let late = now + 3 + i64::from(p.ping.ms.clamp(0, 1000) / 50);
            // What the movement before leaves of itself, and what keys add to it
            let keeps = if s.ground { s.slip * 0.91 } else { 0.91 };
            let sprints = if is_sprinting { 1.3 } else { 1.0 };
            let ground = slows(w, from, below.name, stood && s.ground && last[1].abs() < 1.0e-3 && s.sneaks == 0);
            let inside = old.deflate(0.01);
            let mut stuck = within(w, &inside, 0.0).filter_map(|(_, st)| sticks(st)).reduce(|a, b| [a[0].max(b[0]), a[1].max(b[1])]);
            if stuck.is_some() && !s.stuck && within(w, &inside.moved(back), 0.0).any(|(q, st)| sticks(st).is_some() && touches(&inside, q)) {
                s.unaware = late;
            }
            s.stuck = stuck.is_some();
            if !s.soaked && soaks(w, [0, 1, 2].map(|k| from[k] + back[k])) {
                s.unaware = late;
            }
            if now < s.unaware {
                stuck = None;
            }
            let mut slow = Slow { item: s.uses.is_some() && s.used > 0, sneaks: if s.sneaks > 2 { 0.3 } else { 1.0 }, ground, stuck: stuck.unwrap_or([1.0; 2]) };
            // How far it is too fast, and how far too high
            let over = |slow: Slow, stood: bool, lands: bool, speed: f64, jump: f64, step: f64, gravity: f64| {
                let hops = stood && d[1] > 0.0;
                let keys = if stood { speed * 0.216_000_02 / slip.powi(3) } else { 0.02 * sprints };
                let keys = keys * slow.sneaks * if slow.item { 0.2 } else { 1.0 } + if hops && is_sprinting { 0.2 } else { 0.0 };
                let falls = (last[1] - gravity) * 0.98;
                // It can only step onto something that is there.
                let steps = if lands { step } else { falls };
                let up = if stood { jump.max(steps).max(falls) } else { steps.max(falls) };
                // One cobweb is soon behind it, so what it ignores there counts double.
                let flat = (beyond(d.map(|v| v / slow.stuck[0]), last, keeps * slow.ground) - keys - 0.003).max(0.0) * slow.stuck[0].max(0.5);
                let down = if slow.stuck[1] < 1.0 { (falls.min(-gravity) * slow.stuck[1] - d[1] - 0.003).max(0.0) } else { 0.0 };
                (flat + down, up)
            };
            let too_high = |up: f64| if d[1] - up <= 0.003 { 0.0 } else { (d[1] - up).max(height(d[1]) - height(up)) };
            if p.is_gliding {
                off = ((d[0] * d[0] + d[2] * d[2]).sqrt() - 4.0).max(0.0);
                what = Impossible::GlidesTooFast;
            } else {
                let (flat_off, up) = over(slow, stood, lands, 0.1 * sprints, 0.42, 0.6, 0.08);
                if flat_off > 0.0 || too_high(up) > 0.0 || soaked {
                    let boots = soft_boots(p);
                    // It moves down before it moves to the side, so it may have left the edge it stands on.
                    stood = stood || bears(w, &old, boots) || last[1] <= 0.0 && stands(w, &old.moved([-last[0], 0.0, -last[2]]));
                    lands = lands || bears(w, &new, boots);
                    let all = player_attributes(p);
                    let of = |a: u8| at::compute_value(AttrHolder::Player, a, at::get(&all, a));
                    let fx = &p.vitals.effects;
                    let jump = of(attr::JUMP_STRENGTH) + 0.1 * fx.level(effect_id::JUMP_BOOST) as f64;
                    let gravity = if fx.has(effect_id::SLOW_FALLING) { of(attr::GRAVITY).min(0.01) } else { of(attr::GRAVITY) };
                    let speed = of(attr::MOVEMENT_SPEED).max(0.1 * sprints);
                    if slow.item {
                        // The client knows itself when it has finished.
                        let held = self.hand_item(g, eid, p.use_hand);
                        let lasts = consumable(&held).map_or(140, |c| c.ticks as i64);
                        slow.item = s.used < lasts - 1 || consumable(&held).is_none() && name_of(&held) != "goat_horn";
                    }
                    if slow.sneaks < 1.0 {
                        slow.sneaks = player_attribute(p, "sneaking_speed").clamp(0.0, 1.0);
                    }
                    slow.ground += (1.0 - slow.ground) * if below.name == "slime_block" { 0.0 } else { of(attr::MOVEMENT_EFFICIENCY) };
                    if slow.stuck[0] == 0.25 && fx.has(effect_id::WEAVING) {
                        slow.stuck = [0.5, 0.25];
                    }
                    let step = of(attr::STEP_HEIGHT);
                    let (mut flat_off, mut up) = over(slow, stood, lands, speed, jump, step, gravity);
                    let before = old.moved(back);
                    let wets = soaked || flat_off > 0.0 || too_high(up) > 0.0;
                    let (mut was_in, mut is_in) = if wets { (media(w, &before), media(w, &old)) } else { (DRY, DRY) };
                    let swims = (was_in | is_in) != DRY;
                    if swims && now < s.unaware {
                        (was_in, is_in) = (was_in | DRY, is_in | DRY);
                    }
                    if fx.has(effect_id::DOLPHINS_GRACE) {
                        s.graceful = late;
                    }
                    let strides = of(attr::WATER_MOVEMENT_EFFICIENCY);
                    if strides >= s.strides || now >= s.strides_until {
                        (s.strides, s.strides_until) = (strides, late);
                    }
                    // Where the current takes it, and how deep it stands in it
                    let (mut flow, mut deep) = ([0.0; 3], 0.0);
                    if swims {
                        let mut v = last;
                        deep = fluid_push(w, &old, &mut v, true, 0.014, true, true).height;
                        deep = deep.max(fluid_push(w, &old, &mut v, false, 0.007, true, true).height);
                        flow = [0, 1, 2].map(|k| v[k] - last[k]);
                    }
                    let flows = flow[0].hypot(flow[2]) > 1.0e-6;
                    // Only who stands in shallow water jumps like on land.
                    let leaps = stood && (is_in & DRY != 0 || deep <= 0.45);
                    // `LivingEntity.travelInFluid`: how far it is too fast in water and lava
                    let swum = |slow: Slow| {
                        let factor = if p.moves.swimming { 1.0 } else { slow.sneaks } * if slow.item { 0.2 } else { 1.0 };
                        let hop = if leaps && d[1] > 0.0 && is_sprinting { 0.2 } else { 0.0 };
                        let on_land = if stood { speed * 0.216_000_02 / slip.powi(3) } else { 0.02 * sprints };
                        let friction = if is_sprinting || s.ran { 0.9 } else { 0.8 };
                        let mut least = f64::MAX;
                        // Depth Strider only does half as much for those who do not stand.
                        for h in [s.strides, s.strides / 2.0] {
                            for (was, keeps) in [
                                (DRY, keeps * slow.ground),
                                // Dolphin's Grace makes Depth Strider's friction not count.
                                (WATER, if now < s.graceful { 0.96 } else { friction + (0.546 - friction) * h }),
                                (LAVA, 0.5),
                            ] {
                                for (is, keys) in [(DRY, on_land), (WATER, 0.02 + (speed - 0.02) * h), (LAVA, 0.02)] {
                                    if was_in & was == 0 || is_in & is == 0 {
                                        continue;
                                    }
                                    // The current takes it along once, or twice when it gets into the water, or a bit less.
                                    let off = (0..=if flows { 4 } else { 0 })
                                        .map(|n| beyond([0, 1, 2].map(|k| d[k] / slow.stuck[0] - flow[k] * f64::from(n) / 2.0), last, keeps))
                                        .fold(f64::MAX, f64::min)
                                        - keys * factor
                                        - hop
                                        - 0.003;
                                    // Speed builds up slowly there, so what counts is what it gains by that in the end.
                                    // That is for a little in each movement, not for a single one that is far off.
                                    let off = off.max(0.0);
                                    let gains = match (was | is) & DRY {
                                        0 => (1.0 / (1.0 - keeps)).min(10.0),
                                        _ => 1.0,
                                    };
                                    least = least.min((off + off.min(0.03) * (gains - 1.0)) * slow.stuck[0].max(0.5));
                                }
                            }
                        }
                        least
                    };
                    if swims {
                        flat_off = swum(slow);
                        // Somebody who swims along a wall gets out of it.
                        let bubbles = within(w, &old, 0.0).chain(within(w, &before, 0.0)).any(|(_, st)| name(st) == "bubble_column");
                        // What is left of its speed, and what the jump key and looking up while it swims add
                        let falls = (last[1] - gravity) * 0.98;
                        let left = if was_in == DRY { falls } else { falls.max(last[1] * 0.8).max(0.0) };
                        let left = if beside(w, &old) { left.max(0.3) } else { left };
                        let keys = if is_in == DRY { 0.0 } else { 0.04 + if is_sprinting { 0.06 } else { 0.0 } };
                        up = (left.max(0.0) + keys).max(if lands { step } else { 0.0 }).max(if leaps { jump } else { 0.0 });
                        up = up.max(if bubbles { 1.9 } else { 0.0 });
                    }
                    if too_high(up) > 0.0 {
                        up = up.max(lifts(w, &old, from).unwrap_or(up));
                        if stood && (below.name == "slime_block" || below.name.ends_with("_bed")) {
                            up = up.max(s.fell);
                        }
                    }
                    let up_off = if is_in & DRY == 0 { ((d[1] - up - 0.003) * 3.0).max(0.0) } else { too_high(up) };
                    off = flat_off + up_off;
                    let pushed = if now <= s.push_until { s.push } else { [0.0; 2] };
                    let flat = (d[0] * d[0] + d[2] * d[2]).sqrt();
                    let was = (last[0] * last[0] + last[2] * last[2]).sqrt();
                    let (carried, shoved) = if off > 0.0 && flat < 0.7 && d[1] < 1.0 { odd_entities(g, eid, p) } else { (false, false) };
                    if off == 0.0 {
                    } else if fx.has(effect_id::LEVITATION) && d[1] < 0.06 * fx.level(effect_id::LEVITATION) as f64
                        || carried
                        || shoved && up_off == 0.0
                        || flat < 0.7 && d[1] < 1.0 && shoves(w, &old)
                    {
                        off = 0.0;
                    } else if pushed != [0.0; 2] && flat <= was + pushed[0] + 0.3 && d[1] <= last[1].max(0.0) + pushed[1] + 0.1 {
                        off = 0.0;
                        s.spend(flat_off, d[1] - up.max(0.0));
                    } else if flat_off >= up_off {
                        // What it would have to be without to be in order
                        let without = |slow: Slow| if swims { swum(slow) } else { over(slow, stood, lands, speed, jump, step, gravity).0 } < flat_off;
                        let fast = over(Slow::NOT, stood, lands, speed, jump, step, gravity).0 > 0.0;
                        what = if swims && swum(Slow::NOT) > 0.0 {
                            if fast { Impossible::SwimsTooFast } else { Impossible::IgnoresLiquid }
                        } else if fast && !swims {
                            if stood { Impossible::RunsTooFast } else { Impossible::LeapsTooFar }
                        } else if slow.item && without(Slow { item: false, ..slow }) {
                            Impossible::IgnoresItem
                        } else if slow.sneaks < 1.0 && without(Slow { sneaks: 1.0, ..slow }) {
                            Impossible::IgnoresSneaking
                        } else {
                            Impossible::IgnoresBlock
                        };
                    } else if is_in & DRY == 0 && d[1] <= jump + 0.003 {
                        what = Impossible::IgnoresLiquid;
                    } else if stood {
                        what = Impossible::JumpsTooHigh;
                    } else {
                        let under = Aabb { min: [new.min[0], new.min[1] - 0.3, new.min[2]], max: [new.max[0], new.min[1], new.max[2]] };
                        what = if gap >= 10 && last.iter().chain(&d).all(|v| v.abs() < 0.05) {
                            // It tells once in a while that it still hangs there.
                            off = off.max(0.35);
                            Impossible::Hangs
                        } else if d[1].abs() < 0.1 && wet(w, &under) {
                            Impossible::WalksOnLiquid
                        } else if d[1] <= 0.0 {
                            Impossible::Hovers
                        } else if beside(w, &old) {
                            Impossible::Climbs
                        } else {
                            Impossible::Rises
                        };
                    }
                }
                let falls = (last[1] - 0.08) * 0.98;
                if d[1] > falls {
                    s.fell = (-falls).max(0.0);
                }
            }
        }
        if hurries && !free {
            if off == 0.0 {
                what = Impossible::TooOften;
            }
            off += 0.2;
            s.ahead = s.ahead.min(AHEAD + 5 * ONE);
        }
        s.count(off);
        (s.last, s.ground, s.slip, s.soaked, s.ran) = (Some(d), stood, slip, soaked, is_sprinting);
        // Nobody stands who swims, climbs or glides, and they would go back very far.
        if s.off == 0.0 && (stood || soaked || p.is_gliding || climbs(w, from)) {
            s.safe = Some(from);
        }
        let Some(p) = g.players.get_mut(&eid) else { return true };
        p.moves.watch = s;
        if off == 0.0 || self.may_defy(g, eid, None, from, to, what, off, s.off) {
            return g.players.contains_key(&eid);
        }
        let Some(p) = g.players.get_mut(&eid) else { return false };
        let safe = s.safe.unwrap_or(from);
        let rot = (p.yaw, p.pitch);
        send_teleport(p, safe, rot, 0, self.compression());
        s.safe = Some(safe);
        s.put_back();
        p.moves.watch = s;
        false
    }

    /// Whether a player that says it stands at `to` does, or a plugin takes its word for it. If not, it goes on
    /// falling as far as the server is concerned.
    pub(super) fn believes_ground(&self, g: &mut TenantInner, eid: i32, to: [f64; 3]) -> bool {
        let Some(p) = g.players.get(&eid) else { return true };
        let from = [p.x, p.y, p.z];
        let dy = to[1] - from[1];
        let now = now_ticks();
        let mut s = p.moves.watch;
        let hidden = if now - s.hid <= 5 { s.hidden } else { 0.0 };
        let fallen = p.vitals.fall_distance as f64;
        if dy >= 0.0 && fallen + hidden <= 0.0 || matches!(p.gamemode, 1 | 3) || p.flying || p.is_gliding || !listens(g, EventKind::ImpossibleMove, Phase::Before) {
            return true;
        }
        let Some(w) = g.world_for(p.dimension) else { return true };
        let new = bb(p).moved([0, 1, 2].map(|k| to[k] - from[k]));
        let stands = stands(w, &new) || stands(w, &bb(p).moved([0.0, dy, 0.0])) || bears(w, &new, soft_boots(p)) || climbs(w, to) || wet(w, &new) || shoves(w, &new);
        if stands || odd_entities(g, eid, p).0 {
            s.hidden = 0.0;
        } else {
            let total = hidden + fallen + (-dy).max(0.0);
            if self.may_defy(g, eid, None, from, to, Impossible::ClaimsGround, dy.abs(), total) {
                (s.hidden, s.hid) = (total, now);
            } else {
                s.hidden = 0.0;
                if let Some(p) = g.players.get_mut(&eid) {
                    p.vitals.fall_distance = (fallen + hidden) as f32;
                    p.moves.watch = s;
                }
                return false;
            }
        }
        if let Some(p) = g.players.get_mut(&eid) {
            p.moves.watch = s;
        }
        true
    }

    /// What `believes` does, for what somebody rides. Mounts leap and boats slide on ice, so all there is is a
    /// limit to their speed, and that they fall. Where it has to go back to, if it may not.
    pub(super) fn believes_ride(&self, g: &mut TenantInner, eid: i32, root: i32, to: [f64; 3], new: &Aabb) -> Option<[f64; 3]> {
        if !listens(g, EventKind::ImpossibleMove, Phase::Before) {
            Self::unwatched(g, eid);
            return None;
        }
        let mut s = g.players.get(&eid).map(|p| p.moves.watch).unwrap_or_default();
        let now = now_ticks();
        let hurries = s.hurries(now);
        let Some((w, v)) = riding::body(g, root).and_then(|v| Some((g.world_for(v.dim)?, v))) else { return None };
        let d = [0, 1, 2].map(|k| to[k] - v.pos[k]);
        let mob = g.mobs.iter().find(|m| m.entity_id == root);
        let most = match mob {
            Some(m) if v.kind == "camel" => 2.4f64.max(crate::mob::attribute(m, attr::MOVEMENT_SPEED) * 8.0),
            Some(m) => 0.5 + crate::mob::attribute(m, attr::MOVEMENT_SPEED) * 3.1,
            None => {
                let under = BlockPos::new(v.pos[0].floor() as i32, (v.pos[1] - 0.1).floor() as i32, v.pos[2].floor() as i32);
                let ice = (-1..=1).any(|x| (-1..=1).any(|z| atomic_data::block_def_for_state(w.get_block(BlockPos::new(under.x + x, under.y, under.z + z))).slipperiness > 0.8));
                if ice || s.last.is_some_and(|l| l[0].hypot(l[2]) * 1.05 >= d[0].hypot(d[2]) && s.off == 0.0) { 4.0 } else { 0.9 }
            }
        };
        let pushed = if now <= s.push_until { s.push } else { [0.0; 2] };
        let mut off = (d[0].hypot(d[2]) - most - pushed[0]).max(0.0);
        let mut what = Impossible::RidesTooFast;
        let leashed = g.leash_tag(root).is_some();
        if let Some(last) = s.last.filter(|_| v.kind != "happy_ghast" && !leashed && super::player_move::no_blocks_around(w, new)) {
            let falls = if mob.is_some() { (last[1] - riding::gravity(g, root)) * 0.98 } else { last[1] - riding::gravity(g, root) };
            // From the ground it can leap, which a boat cannot.
            let leaps = mob.filter(|_| stands(w, &v.bb())).map_or(falls, |m| crate::mob::attribute(m, attr::JUMP_STRENGTH).max(0.42) + 0.6);
            let up = (d[1] - leaps.max(falls) - pushed[1] - 0.01).max(0.0);
            if up > off {
                what = Impossible::RideFlies;
            }
            off += up;
        }
        if hurries {
            if off == 0.0 {
                what = Impossible::TooOften;
            }
            off += 0.2;
            s.ahead = s.ahead.min(AHEAD + 5 * ONE);
        }
        s.count(off);
        s.last = Some(d);
        if s.off == 0.0 && stands(w, new) {
            s.safe = Some(to);
        }
        let from = v.pos;
        let Some(p) = g.players.get_mut(&eid) else { return Some(from) };
        p.moves.watch = s;
        if off == 0.0 || self.may_defy(g, eid, Some(root), from, to, what, off, s.off) {
            return None;
        }
        s.put_back();
        if let Some(p) = g.players.get_mut(&eid) {
            p.moves.watch = s;
        }
        Some(s.safe.unwrap_or(from))
    }
}

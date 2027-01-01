//! What the server makes of a player's speed. Clients move by themselves; meanwhile the server lets
//! whatever pushed them, gravity, water and wings carry a player along from where the client said it
//! is, and forgets the place again (`ServerPlayer.doTick`, `LivingEntity.travel`). Others hear the
//! steps of it, and a glide into a wall hurts by it.

use super::living::player_attribute;
use super::player_move::{bb, on_pos};
use crate::combat::effect_id;
use crate::mob::{cos, sin, RAD};
use crate::tenant::{TenantInner, TenantRuntime};
use atomic_data::state_bits;
use atomic_protocol::types::BlockPos;
use atomic_world::overlay::TenantWorld;
use atomic_world::physics::{block_collisions_for, collide_with_step, fluid_push, Aabb, Stance};
use atomic_world::vredstone::tagged;

/// What pulls somebody who stands onto the ground
pub const REST: [f64; 3] = [0.0, -0.078_400_001_525_878_9, 0.0];

/// Where a tick has carried a player to.
pub struct Carried {
    pub at: [f64; 3],
    pub hit_wall: bool,
}

fn name_of(st: u16) -> &'static str {
    atomic_data::block_def_for_state(st).name
}

fn block(p: [f64; 3]) -> BlockPos {
    BlockPos::new(p[0].floor() as i32, p[1].floor() as i32, p[2].floor() as i32)
}

/// `onClimbable`
fn climbs(w: &TenantWorld, at: [f64; 3]) -> bool {
    use atomic_data::block_state::get_property as prop;
    let p = block(at);
    let st = w.get_block(p);
    tagged(st, "climbable")
        || tagged(st, "trapdoors") && prop(st, "open") == Some("true") && {
            let below = w.get_block(BlockPos::new(p.x, p.y - 1, p.z));
            name_of(below) == "ladder" && prop(below, "facing") == prop(st, "facing")
        }
}

/// `getBlockSpeedFactor`, `getBlockJumpFactor`
fn factor(w: &TenantWorld, b: &Aabb, at: [f64; 3], ground: bool, f: impl Fn(&str) -> f32) -> f32 {
    let here = name_of(w.get_block(block(at)));
    let k = f(here);
    if k != 1.0 || matches!(here, "water" | "bubble_column") {
        return k;
    }
    f(name_of(w.get_block(on_pos(w, b, at, ground, 0.500_001f32 as f64))))
}

impl TenantRuntime {
    /// A riptide lifts whoever stands off the ground (`Entity.move`).
    pub(crate) fn hops(&self, g: &mut TenantInner, eid: i32) {
        let Some(p) = g.players.get(&eid).filter(|p| p.on_ground) else { return };
        let Some(w) = g.world_for(p.dimension) else { return };
        let up = atomic_world::physics::collide(w, &bb(p), [0.0, 1.199_999_9f32 as f64, 0.0])[1];
        if let Some(p) = g.players.get_mut(&eid) {
            p.y += up;
            p.on_ground = false;
        }
    }

    /// `doWaterSplashEffect`, for whoever has just come into water at a speed.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn splash(
        &self,
        g: &mut TenantInner,
        dim: atomic_world::Dimension,
        at: [f64; 3],
        v: [f64; 3],
        id: i32,
        sound: &str,
        source: i32,
    ) {
        let k = 0.2f32 as f64;
        let vol = ((v[0] * v[0] * k + v[1] * v[1] + v[2] * v[2] * k).sqrt() as f32 * 0.2).min(1.0);
        let fast = vol >= 0.25 && sound == "entity.player.splash";
        let r = |n: u64| crate::tenant::rnd_unit((g.meta.world_age as u64) << 20 ^ (id as u64) << 2 ^ n) as f32;
        let pitch = 1.0 + (r(0) - r(1)) * 0.4;
        let sound = if fast { "entity.player.splash.high_speed" } else { sound };
        g.play_sound(
            dim,
            (at[0], at[1], at[2]),
            sound,
            source,
            vol,
            pitch,
            (source == 7).then_some(id),
            self.compression(),
        );
        g.game_event(dim, atomic_world::sculk::Event::Splash, at, id, 0);
    }

    /// `maybeDoSlideAchievement`, `maybeDoSlideEffects`
    fn slides(&self, g: &mut TenantInner, eid: i32) {
        if g.meta.world_age % 20 == 0 {
            self.criterion(g, eid, "slide_down_block", &|_, w, _| {
                w["block"].as_str().is_none_or(|b| b.ends_with("honey_block"))
            });
        }
        let Some(dim) = g.players.get(&eid).map(|p| p.dimension) else { return };
        let w = g.world_for_mut(dim);
        let (heard, seen) = (w.rand_int(5) == 0, w.rand_int(5) == 0);
        if heard {
            self.player_sound(g, eid, "block.honey_block.slide", 7, 1.0, 1.0, true);
        }
        if seen {
            g.to_watchers(eid, atomic_protocol::packets::encode_entity_event(eid, 53, self.compression()));
        }
    }

    /// `Player.jumpFromGround`, for the speed the server thinks of
    pub(crate) fn leaps(&self, g: &mut TenantInner, eid: i32) {
        let Some(p) = g.players.get(&eid) else { return };
        let Some(w) = g.world_for(p.dimension) else { return };
        let k = factor(w, &bb(p), [p.x, p.y, p.z], true, |n| if n == "honey_block" { 0.5 } else { 1.0 });
        let power = (player_attribute(p, "jump_strength") as f32 * k
            + 0.1 * p.vitals.effects.level(effect_id::JUMP_BOOST) as f32) as f64;
        if power <= 1.0e-5f32 as f64 {
            return;
        }
        let v = g.speed_of(eid);
        let Some(p) = g.players.get_mut(&eid) else { return };
        let mut v = [v[0], v[1].max(power), v[2]];
        if p.vitals.is_sprinting {
            let yaw = p.yaw * RAD;
            v[0] -= sin(yaw) as f64 * 0.2;
            v[2] += cos(yaw) as f64 * 0.2;
        }
        p.moves.speed = v;
    }

    /// The part of `ServerPlayer.doTick` that moves players about.
    pub(crate) fn carry_players(&self, g: &mut TenantInner) {
        let ids: Vec<i32> = g.players.keys().copied().collect();
        for eid in ids {
            let Some(p) = g.players.get_mut(&eid) else { continue };
            p.moves.grace = (p.moves.grace - 1).max(0);
            let [wet, under, lava] = p.moves.contact;
            if let Some(to) = self.drift(g, eid, wet, lava) {
                self.tick_pose(g, eid, wet, under, to);
            }
        }
    }

    /// One tick of `travel` for a player.
    pub(crate) fn drift(&self, g: &mut TenantInner, eid: i32, in_water: bool, in_lava: bool) -> Option<Carried> {
        let p = g.players.get_mut(&eid)?;
        let from = [p.x, p.y, p.z];
        if p.riding_vehicle.is_some() || p.gamemode == 3 || p.sleep.bed.is_some() {
            p.moves.speed = [0.0; 3];
            return Some(Carried { at: from, hit_wall: false });
        }
        let came_in = !std::mem::replace(&mut p.moves.wet, in_water) && in_water;
        // Whoever stands about on dry land goes nowhere, and neither does who hovers.
        let plain = p.attributes.is_empty() && p.vitals.effects.list.is_empty();
        if p.shoved.is_none()
            && plain
            && !in_water
            && !in_lava
            && !p.is_gliding
            && p.moves.speed == if p.flying { [0.0; 3] } else { REST }
            && (p.on_ground || p.flying)
        {
            return Some(Carried { at: from, hit_wall: false });
        }
        let mut v = p.shoved.unwrap_or(p.moves.speed);
        let (dim, flying, gliding, sprints, b) = (p.dimension, p.flying, p.is_gliding, p.vitals.is_sprinting, bb(p));
        let mut ground = p.on_ground;
        let (yaw, pitch) = (p.yaw * RAD, p.pitch * RAD);
        let attr = |name: &str, usual: f64| if p.attributes.is_empty() { usual } else { player_attribute(p, name) };
        let (step, levitates) = (attr("step_height", 0.6), p.vitals.effects.level(effect_id::LEVITATION));
        let (slow, graceful) =
            (p.vitals.effects.has(effect_id::SLOW_FALLING), p.vitals.effects.has(effect_id::DOLPHINS_GRACE));
        let gravity = attr("gravity", 0.08);
        let pull = |y: f64| if y <= 0.0 && slow { gravity.min(0.01) } else { gravity };
        let wading = if in_water { player_attribute(p, "water_movement_efficiency") as f32 } else { 0.0 };
        let easy = player_attribute(p, "movement_efficiency") as f32;
        let (sneaks, swims) = (p.vitals.is_sneaking, p.moves.swimming);
        let w = g.world_for(dim)?;
        let hot = dim.is_nether();
        let mut lava = 0.0;
        if in_water {
            fluid_push(w, &b, &mut v, true, 0.014, !flying, true);
        }
        let entered = v;
        if in_lava {
            lava =
                fluid_push(w, &b, &mut v, false, if hot { 0.007 } else { 0.002_333_333_333_333_333_5 }, !flying, true)
                    .height;
        }
        if v[0] * v[0] + v[2] * v[2] < 9.0e-6 {
            (v[0], v[2]) = (0.0, 0.0);
        }
        if v[1].abs() < 0.003 {
            v[1] = 0.0;
        }
        if swims {
            let d = -sin(pitch) as f64;
            let over = BlockPos::new(from[0].floor() as i32, (from[1] + 0.9).floor() as i32, from[2].floor() as i32);
            if d <= 0.0 || state_bits::fluid_kind(w.get_block(over)) != 0 {
                v[1] += (d - v[1]) * if d < -0.2 { 0.085 } else { 0.06 };
            }
        }
        let hovers = v[1];
        let (mut at, mut hit_wall, mut moved, mut hurts) = (from, false, [0.0; 3], 0.0);
        // Entity.move
        let mut go = |v: &mut [f64; 3], ground: &mut bool| {
            let mv = *v;
            let r = if mv == [0.0; 3] { mv } else { collide_with_step(w, &b, mv, *ground, step, sneaks) };
            moved = r;
            at = [0, 1, 2].map(|k| from[k] + r[k]);
            let (hx, hz) = ((mv[0] - r[0]).abs() >= 1.0e-5, (mv[2] - r[2]).abs() >= 1.0e-5);
            hit_wall = hx || hz;
            let landed = mv[1] != r[1];
            if mv[1] != 0.0 {
                *ground = landed && mv[1] < 0.0;
            }
            if hx {
                v[0] = 0.0;
            }
            if hz {
                v[2] = 0.0;
            }
            let b = b.moved(r);
            if landed {
                let n = name_of(w.get_block(on_pos(w, &b, at, *ground, 0.2f32 as f64)));
                v[1] = if sneaks || v[1] >= 0.0 {
                    0.0
                } else if n == "slime_block" {
                    -v[1]
                } else if n.ends_with("_bed") {
                    -v[1] * 0.66f32 as f64
                } else {
                    0.0
                };
            }
            let f = factor(w, &b, at, *ground, |n| if matches!(n, "soul_sand" | "honey_block") { 0.4 } else { 1.0 });
            let f = (f + easy * (1.0 - f)) as f64;
            (v[0], v[2]) = (v[0] * f, v[2] * f);
            (at, hit_wall)
        };
        let sinks = |v: &mut [f64; 3], g: f64, falls: bool| {
            if g != 0.0 && !sprints {
                v[1] = if falls && (v[1] - 0.005).abs() >= 0.003 && (v[1] - g / 16.0).abs() < 0.003 {
                    -0.003
                } else {
                    v[1] - g / 16.0
                };
            }
        };
        let climbing = climbs(w, from);
        let (falls, down) = (v[1] <= 0.0, pull(v[1]));
        if (in_water || in_lava) && !flying {
            if in_water {
                let mut f = if sprints { 0.9f32 } else { 0.8 };
                let k = if ground { wading } else { wading * 0.5 };
                if k > 0.0 {
                    f += (0.546_000_06 - f) * k;
                }
                if graceful {
                    f = 0.96;
                }
                let (to, wall) = go(&mut v, &mut ground);
                if wall && climbs(w, to) {
                    v[1] = 0.2;
                }
                v = [v[0] * f as f64, v[1] * 0.8f32 as f64, v[2] * f as f64];
                sinks(&mut v, down, falls);
            } else {
                go(&mut v, &mut ground);
                (v[0], v[2]) = (v[0] * 0.5, v[2] * 0.5);
                if lava <= 0.4 {
                    v[1] *= 0.8f32 as f64;
                    sinks(&mut v, down, falls);
                } else {
                    v[1] *= 0.5;
                }
                v[1] -= down / 4.0;
            }
            if hit_wall {
                let b = b.moved([v[0], v[1] + 0.6f32 as f64, v[2]]);
                let wet = |b: &Aabb| {
                    fluid_push(w, b, &mut [0.0; 3], true, 0.0, false, true).touching
                        || fluid_push(w, b, &mut [0.0; 3], false, 0.0, false, true).touching
                };
                if block_collisions_for(w, &b, Stance { feet: at[1], descending: sneaks }).is_empty() && !wet(&b) {
                    v[1] = 0.3f32 as f64;
                }
            }
        } else if gliding && !climbing {
            let before = (v[0] * v[0] + v[2] * v[2]).sqrt();
            let look = [(-sin(yaw) * cos(pitch)) as f64, (cos(yaw) * cos(pitch)) as f64];
            let flat = (look[0] * look[0] + look[1] * look[1]).sqrt();
            let c2 = (pitch as f64).cos().powi(2);
            v[1] += down * (-1.0 + c2 * 0.75);
            if v[1] < 0.0 && flat > 0.0 {
                let d = v[1] * -0.1 * c2;
                v = [v[0] + look[0] * d / flat, v[1] + d, v[2] + look[1] * d / flat];
            }
            if pitch < 0.0 && flat > 0.0 {
                let d = before * -sin(pitch) as f64 * 0.04;
                v = [v[0] - look[0] * d / flat, v[1] + d * 3.2, v[2] - look[1] * d / flat];
            }
            if flat > 0.0 {
                v[0] += (look[0] / flat * before - v[0]) * 0.1;
                v[2] += (look[1] / flat * before - v[2]) * 0.1;
            }
            v = [v[0] * 0.99f32 as f64, v[1] * 0.98f32 as f64, v[2] * 0.99f32 as f64];
            go(&mut v, &mut ground);
            if hit_wall {
                hurts = ((before - (v[0] * v[0] + v[2] * v[2]).sqrt()) * 10.0 - 3.0) as f32;
            }
        } else {
            let f = if ground {
                atomic_data::block_def_for_state(w.get_block(on_pos(w, &b, from, true, 0.500_001f32 as f64)))
                    .slipperiness
            } else {
                1.0
            };
            let f = (f * 0.91f32) as f64;
            if climbing {
                let k = 0.15f32 as f64;
                v = [v[0].clamp(-k, k), v[1].max(-k), v[2].clamp(-k, k)];
                if v[1] < 0.0 && sneaks && name_of(w.get_block(block(from))) != "scaffolding" {
                    v[1] = 0.0;
                }
            }
            let (to, wall) = go(&mut v, &mut ground);
            if wall && climbs(w, to) {
                v[1] = 0.2;
            }
            if levitates > 0 {
                v[1] += (0.05 * levitates as f64 - v[1]) * 0.2;
            } else {
                v[1] -= pull(v[1]);
            }
            v = [v[0] * f, v[1] * 0.98f32 as f64, v[2] * f];
        }
        if flying {
            v[1] = hovers * 0.6;
        }
        // HoneyBlock.entityInside
        let mut honey = false;
        if !ground && v[1] < -0.156 {
            let (c, width) = (b.moved(moved).deflate(1.0e-5), b.max[0] - b.min[0]);
            let r = |i: usize| c.min[i].floor() as i32..=c.max[i].floor() as i32;
            honey = r(0).any(|x| {
                r(1).any(|y| {
                    r(2).any(|z| {
                        let q = BlockPos::new(x, y, z);
                        name_of(w.get_block(q)) == "honey_block" && super::entity_tick::slides_down(q, &at, width, v[1])
                    })
                })
            });
        }
        if honey {
            v = super::entity_tick::slid(v);
            self.slides(g, eid);
        }
        let p = g.players.get_mut(&eid)?;
        if honey {
            p.vitals.fall_distance = 0.0;
        }
        p.moves.speed = v;
        // Until its client says otherwise
        p.on_ground = ground;
        if p.shoved.is_some() {
            p.shoved = Some(v);
        }
        if came_in {
            self.splash(g, dim, from, entered, eid, "entity.player.splash", 7);
        }
        if moved != [0.0; 3] {
            self.player_steps(g, eid, moved, at, ground);
        }
        if hurts > 0.0 {
            // getFallDamageSound
            let s = if hurts as i32 > 4 { "entity.player.big_fall" } else { "entity.player.small_fall" };
            self.player_sound(g, eid, s, 7, 1.0, 1.0, true);
            self.damage_player_locked(g, eid, hurts, super::living::damage_id("fly_into_wall"), None);
        }
        Some(Carried { at, hit_wall })
    }
}

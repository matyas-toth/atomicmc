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
use atomic_world::physics::{block_collisions, collide_with_step, fluid_push, Aabb};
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
    tagged(st, "climbable") || tagged(st, "trapdoors") && prop(st, "open") == Some("true") && {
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
    /// `Player.jumpFromGround`, for the speed the server thinks of
    pub(crate) fn leaps(&self, g: &mut TenantInner, eid: i32) {
        let Some(p) = g.players.get(&eid) else { return };
        let Some(w) = g.world_for(p.dimension) else { return };
        let k = factor(w, &bb(p), [p.x, p.y, p.z], true, |n| if n == "honey_block" { 0.5 } else { 1.0 });
        let power = (player_attribute(p, "jump_strength") as f32 * k + 0.1 * p.vitals.effects.level(effect_id::JUMP_BOOST) as f32) as f64;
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

    /// One tick of `travel` for a player.
    pub(crate) fn drift(&self, g: &mut TenantInner, eid: i32) -> Option<Carried> {
        let p = g.players.get(&eid)?;
        let from = [p.x, p.y, p.z];
        let stays = Carried { at: from, hit_wall: false };
        if p.riding_vehicle.is_some() || p.gamemode == 3 || p.vitals.is_dead || p.sleep.bed.is_some() {
            if p.moves.speed != [0.0; 3] {
                g.players.get_mut(&eid)?.moves.speed = [0.0; 3];
            }
            return Some(stays);
        }
        let mut v = p.moves.speed;
        let (dim, ground, flying, b) = (p.dimension, p.on_ground, p.flying, bb(p));
        let w = g.world_for(dim)?;
        let (mut water, mut lava) = (Default::default(), Default::default());
        let feet = w.get_block(block(from));
        // Whoever stands about on dry land goes nowhere.
        let still = v[0] == 0.0 && v[2] == 0.0;
        if !(still && ground && v[1] <= 0.0 && v[1] >= REST[1] && state_bits::fluid_kind(feet) == 0) {
            water = fluid_push(w, &b, &mut v, true, 0.014, !flying, true);
            let k = if dim == atomic_world::Dimension::Nether { 0.007 } else { 0.002_333_333_333_333_333_5 };
            lava = fluid_push(w, &b, &mut v, false, k, !flying, true);
        } else if !p.is_gliding && !p.vitals.effects.has(effect_id::LEVITATION) {
            let g = player_attribute(p, "gravity");
            g_rest(g, p, &mut v);
            g_store(g_ref(), &mut v);
        }
        None
    }
}

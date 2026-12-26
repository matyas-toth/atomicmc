//! Iron golems in and around villages: where they walk, flowers for villagers, and players who
//! behaved badly there.

use super::nav::bottom_center;
use super::goals::{half, COMBAT, LOOK, MOVE, PEACEFUL};
use super::{Cx, Ent};
use atomic_protocol::types::BlockPos;
use atomic_world::physics::Aabb;
use atomic_world::poi::Occupancy;
use std::f64::consts::FRAC_PI_2;

#[derive(Debug, Clone, Copy)]
pub enum Duty {
    /// `MoveBackToVillageGoal`
    Back { to: [f64; 3] },
    /// `GolemRandomStrollInVillageGoal`
    Rounds { to: [f64; 3] },
    /// `OfferFlowerGoal`
    Flower { to: i32, time: i32 },
}

pub fn traits(d: &Duty) -> (u8, bool) {
    match d {
        Duty::Back { .. } | Duty::Rounds { .. } => (MOVE, false),
        Duty::Flower { .. } => (MOVE | LOOK, false),
    }
}

fn villagers(c: &Cx, b: &Aabb) -> Vec<Ent> {
    c.mobs_in(b).filter(|e| atomic_data::entity_def(e.kind).is_some_and(|d| d.name == "villager")).collect()
}

/// `SectionPos.center` below the middle
fn center(s: [i32; 3]) -> BlockPos {
    BlockPos::new((s[0] << 4) + 8, (s[1] << 4) + 8, (s[2] << 4) + 8)
}

fn sections(at: BlockPos, r: i32) -> impl Iterator<Item = [i32; 3]> {
    let s = [at.x >> 4, at.y >> 4, at.z >> 4];
    (-r..=r).flat_map(move |z| (-r..=r).flat_map(move |y| (-r..=r).map(move |x| [s[0] + x, s[1] + y, s[2] + z])))
}

fn towards(c: &mut Cx, to: [f64; 3]) -> Option<[f64; 3]> {
    let p = c.pos();
    c.land_pos_dir(10, 7, to[0] - p[0], to[2] - p[2])
}

fn to_a_villager(c: &mut Cx) -> Option<[f64; 3]> {
    let b = c.bb().inflate(32.0);
    let now = c.now as i64;
    let l: Vec<Ent> = villagers(c, &b).into_iter().filter(|e| super::index_of(c.g, e.id).is_some_and(|i| super::villagers::wants_golem(&c.g.mobs[i], now))).collect();
    let e = l.get(c.rng().int(l.len().max(1) as i32) as usize).copied()?;
    towards(c, e.pos())
}

fn to_a_point(c: &mut Cx) -> Option<[f64; 3]> {
    let at = c.block();
    let l: Vec<[i32; 3]> = sections(at, 2).filter(|s| c.w().sections_to_village(center(*s)) == 0).collect();
    let s = l.get(c.rng().int(l.len().max(1) as i32) as usize).copied()?;
    let l = c.w().pois_near(center(s), 8, Occupancy::Any, |_| true);
    let l: Vec<_> = l.into_iter().filter(|p| p.used > 0).collect();
    let p = l.get(c.rng().int(l.len().max(1) as i32) as usize)?.pos;
    towards(c, bottom_center(p))
}

pub fn can_use(c: &mut Cx, d: &mut Duty) -> bool {
    match d {
        Duty::Back { to } => {
            let at = c.block();
            if c.is_village(at) || c.ridden() || c.rng().int(half(10)) != 0 {
                return false;
            }
            // BehaviorUtils.findSectionClosestToVillage
            let here = c.w().sections_to_village(at);
            let near = sections(at, 2).map(|s| (c.w().sections_to_village(center(s)), s)).filter(|s| s.0 < here).min_by_key(|s| s.0);
            let Some((_, s)) = near else { return false };
            let p = c.random_pos_towards(10, 7, bottom_center(center(s)), FRAC_PI_2);
            p.is_some_and(|p| {
                *to = p;
                true
            })
        }
        Duty::Rounds { to } => {
            if c.ridden() || c.rng().int(half(240)) != 0 {
                return false;
            }
            let (which, any) = (c.rng().f32(), c.rng().f32() < 0.3);
            let p = if any {
                None
            } else if which < 0.7 {
                to_a_villager(c).or_else(|| to_a_point(c))
            } else {
                to_a_point(c).or_else(|| to_a_villager(c))
            };
            p.or_else(|| c.land_pos(10, 7)).is_some_and(|p| {
                *to = p;
                true
            })
        }
        Duty::Flower { to, .. } => {
            if !c.bright_outside() || c.rng().int(8000) != 0 {
                return false;
            }
            let b = c.bb();
            let b = Aabb { min: [b.min[0] - 6.0, b.min[1] - 2.0, b.min[2] - 6.0], max: [b.max[0] + 6.0, b.max[1] + 2.0, b.max[2] + 6.0] };
            let mut l = villagers(c, &b);
            l.retain(|e| c.test(PEACEFUL.range(6.0), e));
            let p = c.pos();
            let Some(e) = l.into_iter().min_by(|a, b| a.dist2(p).total_cmp(&b.dist2(p))) else { return false };
            *to = e.id;
            true
        }
    }
}

pub fn continues(c: &mut Cx, d: &mut Duty) -> bool {
    match d {
        Duty::Back { .. } | Duty::Rounds { .. } => !c.ai().nav.done() && !c.ridden(),
        Duty::Flower { time, .. } => *time > 0,
    }
}

pub fn start(c: &mut Cx, d: &mut Duty) {
    match d {
        Duty::Back { to } | Duty::Rounds { to } => {
            let to = *to;
            c.go_to(to, 0.6);
        }
        Duty::Flower { time, .. } => {
            *time = half(400);
            c.event(11);
        }
    }
}

pub fn stop(c: &mut Cx, d: &mut Duty) {
    match d {
        Duty::Back { .. } | Duty::Rounds { .. } => c.aim().nav.stop(),
        Duty::Flower { .. } => c.event(34),
    }
}

pub fn run(c: &mut Cx, d: &mut Duty) {
    if let Duty::Flower { to, time } = d {
        if let Some(e) = c.ent(*to) {
            c.look_at_ent(&e, 30.0, 30.0);
        }
        *time -= 1;
    }
}

/// `DefendVillageTargetGoal`: a player who is not liked at all.
pub fn culprit(c: &mut Cx) -> Option<i32> {
    let b = c.bb();
    let b = Aabb { min: [b.min[0] - 10.0, b.min[1] - 8.0, b.min[2] - 10.0], max: [b.max[0] + 10.0, b.max[1] + 8.0, b.max[2] + 10.0] };
    let mut who: Vec<Ent> = c.players().filter(|p| p.alive && p.bb().intersects(&b)).collect();
    if who.is_empty() {
        return None;
    }
    let mut l = villagers(c, &b);
    l.retain(|e| c.test(COMBAT.range(64.0), e));
    who.retain(|e| c.test(COMBAT.range(64.0), e));
    let mut found = None;
    for v in l {
        let Some(v) = super::index_of(c.g, v.id).and_then(|i| crate::vanilla::villager::villager(&c.g.mobs[i])) else { continue };
        for p in &who {
            if c.g.players.get(&p.id).is_some_and(|q| v.reputation(q.uuid) <= -100) {
                found = Some(*p);
            }
        }
    }
    found.filter(|p| p.gamemode != 1 && p.gamemode != 3).map(|p| p.id)
}

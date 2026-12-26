//! Mobs that only fight those who wronged them (`NeutralMob`), and how zombified piglins stand by
//! each other.

use super::{index_of, Cx};
use crate::mob_ai::WorldMob;
use crate::tenant::{TenantInner, TenantRuntime};
use crate::vanilla::attributes::attr;
use crate::vanilla::gamerules::rule;
use uuid::Uuid;

/// What a zombified piglin waits for before it is heard and before it calls others.
#[derive(Debug, Clone, Copy, Default)]
pub struct Grudge {
    yell: i32,
    alert: i32,
    had: bool,
}

pub fn is_neutral(name: &str) -> bool {
    matches!(name, "bee" | "enderman" | "iron_golem" | "polar_bear" | "wolf" | "zombified_piglin")
}

/// `getPersistentAngerTarget`
pub fn angry_at(m: &WorldMob) -> Option<Uuid> {
    m.keep.as_ref().and_then(|k| k.angry_at)
}

/// `stopBeingAngry`
pub fn calm(m: &mut WorldMob) {
    m.last_hurt_by = None;
    m.anger_target = None;
    if let Some(k) = m.keep.as_mut() {
        k.angry_at = None;
    }
    if let Some(a) = m.ai.as_mut() {
        a.target = None;
    }
    m.anger_ticks = 0;
}

/// Somebody a mob holds a grudge against, `ticks` long.
pub fn hold(m: &mut WorldMob, who: i32, uuid: Uuid, ticks: i32) {
    m.anger_target = Some(who);
    m.keep_mut().angry_at = Some(uuid);
    m.anger_ticks = ticks as u16;
}

fn uuid_of(g: &TenantInner, id: i32) -> Option<Uuid> {
    g.players.get(&id).map(|p| p.uuid).or_else(|| index_of(g, id).map(|i| g.mobs[i].uuid))
}

/// Who that is, if it is in this world.
fn find(g: &TenantInner, u: Uuid) -> Option<(i32, bool)> {
    g.players.values().find(|p| p.uuid == u).map(|p| (p.entity_id, true)).or_else(|| g.mobs.iter().find(|m| m.uuid == u).map(|m| (m.entity_id, false)))
}

/// `tickInitialPersistentAnger`: it remembers whom it was after.
pub fn begin(c: &mut Cx) {
    let Some(u) = angry_at(c.m()) else { return };
    if let Some((id, _)) = find(c.g, u) {
        c.mm().anger_target = Some(id);
        c.set_target(Some(id));
    }
}

/// `startPersistentAngerTimer`
fn time(c: &mut Cx) -> i32 {
    400 + c.rng().int(381)
}

/// `updatePersistentAnger`; `patient` ones stay angry for as long as they are after a player.
pub fn update(c: &mut Cx, patient: bool) {
    let target = c.ai().target.and_then(|t| c.ent(t));
    let at = angry_at(c.m());
    // The dead are still there for a second.
    let fell = c.m().anger_target.is_some_and(|t| c.g.dying.iter().any(|d| d.id == t));
    if target.is_none_or(|t| !t.alive) && at.is_some_and(|u| fell || find(c.g, u).is_some_and(|f| !f.1)) {
        calm(c.mm());
        return;
    }
    if let Some(t) = target {
        let u = uuid_of(c.g, t.id);
        if u.is_some() && u != at {
            let n = time(c);
            hold(c.mm(), t.id, u.unwrap_or_default(), n);
        }
    }
    if c.m().anger_ticks > 0 && !(patient && target.is_some_and(|t| t.player)) {
        c.mm().anger_ticks -= 1;
        if c.m().anger_ticks == 0 {
            calm(c.mm());
        }
    }
}

/// `forgetCurrentTargetAndRefreshUniversalAnger`
pub fn refresh(c: &mut Cx, others: bool) {
    calm(c.mm());
    c.mm().anger_ticks = time(c) as u16;
    if !others {
        return;
    }
    let (r, p, kind, dim, id) = (c.attr(attr::FOLLOW_RANGE), c.pos(), c.m().entity_type_id, c.dim, c.id);
    let near: Vec<usize> = (0..c.g.mobs.len()).filter(|i| close(&c.g.mobs[*i], kind, dim, id, p, r)).collect();
    for i in near {
        let n = time(c);
        let m = &mut c.g.mobs[i];
        calm(m);
        m.anger_ticks = n as u16;
    }
}

/// Another one of its kind within `unitCubeFromLowerCorner(pos).inflate(r, 10, r)`.
fn close(m: &WorldMob, kind: u16, dim: atomic_world::Dimension, id: i32, p: [f64; 3], r: f64) -> bool {
    let (w, h, _) = super::dims(m);
    let w = w / 2.0;
    m.entity_type_id == kind
        && m.dimension == dim
        && m.entity_id != id
        && m.health > 0.0
        && m.x + w > p[0] - r
        && m.x - w < p[0] + 1.0 + r
        && m.z + w > p[2] - r
        && m.z - w < p[2] + 1.0 + r
        && m.y + h > p[1] - 10.0
        && m.y < p[1] + 11.0
}

/// `ZombifiedPiglin.customServerAiStep`
pub fn piglin(c: &mut Cx) {
    let target = c.ai().target;
    let mut g = c.ai().grudge;
    if target.is_some() && !g.had {
        g.yell = c.rng().int(21);
        g.alert = 80 + c.rng().int(41);
    }
    g.had = target.is_some();
    let angry = c.m().anger_ticks > 0;
    c.set_speed_modifier("minecraft:attacking", (angry && !c.m().is_baby).then_some(0.05));
    if angry && g.yell > 0 {
        g.yell -= 1;
        if g.yell == 0 {
            let voice = super::sounds::voice_pitch(c);
            let v = super::sounds::volume(c.m());
            c.sound("entity.zombified_piglin.angry", v * 2.0, voice * 1.8);
        }
    }
    c.aim().grudge = g;
    update(c, true);
    let Some(t) = c.target() else { return };
    if g.alert > 0 {
        g.alert -= 1;
    } else {
        if c.sees(&t) {
            let (r, p, kind, dim, id) = (c.attr(attr::FOLLOW_RANGE), c.pos(), c.m().entity_type_id, c.dim, c.id);
            for m in c.g.mobs.iter_mut().filter(|m| close(m, kind, dim, id, p, r)) {
                if let Some(a) = m.ai.as_mut().filter(|a| a.target.is_none()) {
                    a.target = Some(t.id);
                }
            }
        }
        g.alert = 80 + c.rng().int(41);
    }
    c.aim().grudge = g;
}

impl TenantRuntime {
    /// `ServerPlayer.tellNeutralMobsThatIDied`
    pub(crate) fn forgive(&self, g: &mut TenantInner, eid: i32) {
        if !g.gamerules.get_bool(rule::FORGIVE_DEAD_PLAYERS) {
            return;
        }
        let Some((u, dim, p)) = g.players.get(&eid).map(|p| (p.uuid, p.dimension, [p.x, p.y, p.z])) else { return };
        for m in g.mobs.iter_mut().filter(|m| m.dimension == dim && angry_at(m) == Some(u)) {
            if (m.x - p[0]).abs() < 33.5 && (m.z - p[2]).abs() < 33.5 && (m.y - p[1]).abs() < 13.0 {
                calm(m);
            }
        }
    }
}

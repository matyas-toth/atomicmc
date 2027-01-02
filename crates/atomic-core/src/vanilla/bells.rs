//! `BellBlockEntity`: who hears a bell, and the raiders it gives away.

use crate::combat::effect_id::GLOWING;
use crate::mob::brain::center;
use crate::mob_ai::WorldMob;
use crate::tenant::{TenantInner, TenantRuntime};
use atomic_protocol::types::BlockPos;
use atomic_world::Dimension;

/// `MIN_TICKS_BETWEEN_SEARCHES`
const BETWEEN_SEARCHES: i64 = 60;
const HEARD: f64 = 32.0;
const SHOWN: f64 = 48.0;

/// A bell that rang not long ago.
#[derive(Debug, Default)]
pub struct Bell {
    dim: Dimension,
    pos: BlockPos,
    /// `lastRingTimestamp`
    searched: i64,
    /// `nearbyEntities`
    near: Vec<i32>,
    shaking: bool,
    ticks: u32,
    resonating: bool,
    resonation: u32,
}

fn within(m: &WorldMob, p: BlockPos, r: f64) -> bool {
    let c = center(p);
    (m.x - c[0]).powi(2) + (m.y - c[1]).powi(2) + (m.z - c[2]).powi(2) < r * r
}

fn raider(m: &WorldMob) -> bool {
    atomic_data::entity_tag_id_by_name("raiders").is_some_and(|t| atomic_data::entity_has_tag(t, m.entity_type_id))
}

impl Bell {
    fn there<'a>(&'a self, g: &'a TenantInner, r: f64) -> impl Iterator<Item = &'a WorldMob> {
        g.mobs.iter().filter(move |m| {
            m.dimension == self.dim && m.health > 0.0 && self.near.contains(&m.entity_id) && within(m, self.pos, r)
        })
    }
}

impl TenantRuntime {
    /// `BellBlockEntity.triggerEvent`
    pub(crate) fn bell_rings(&self, g: &mut TenantInner, dim: Dimension, pos: BlockPos) {
        let now = g.meta.world_age;
        let i = g.bells.iter().position(|b| (b.dim, b.pos) == (dim, pos)).unwrap_or_else(|| {
            g.bells.push(Bell { dim, pos, searched: now - BETWEEN_SEARCHES - 1, ..Bell::default() });
            g.bells.len() - 1
        });
        let mut b = std::mem::take(&mut g.bells[i]);
        if now > b.searched + BETWEEN_SEARCHES {
            b.searched = now;
            // The box of the block, 48 blocks larger
            let c = center(pos);
            let inside = |m: &WorldMob| [m.x - c[0], m.y - c[1], m.z - c[2]].iter().all(|d| d.abs() < SHOWN + 0.5);
            b.near = g
                .mobs
                .iter()
                .filter(|m| m.dimension == dim && m.health > 0.0 && inside(m))
                .map(|m| m.entity_id)
                .collect();
        }
        let heard: Vec<i32> = b.there(g, HEARD).map(|m| m.entity_id).collect();
        self.bell_heard(g, &heard);
        (b.resonation, b.ticks, b.shaking) = (0, 0, true);
        g.bells[i] = b;
    }

    /// `BellBlockEntity.serverTick`
    pub(crate) fn tick_bells(&self, g: &mut TenantInner) {
        let now = g.meta.world_age;
        let mut bells = std::mem::take(&mut g.bells);
        bells.retain_mut(|b| {
            let st = g.world_for(b.dim).map_or(0, |w| w.get_block(b.pos));
            if atomic_data::block_def_for_state(st).name != "bell" {
                return false;
            }
            b.ticks += b.shaking as u32;
            if b.ticks >= 50 {
                (b.shaking, b.ticks) = (false, 0);
                if !b.resonating {
                    b.near.clear();
                }
            }
            if b.ticks >= 5 && b.resonation == 0 && b.there(g, HEARD).any(raider) {
                b.resonating = true;
                let at = center(b.pos);
                g.play_sound(
                    b.dim,
                    (at[0], at[1], at[2]),
                    "block.bell.resonate",
                    4,
                    1.0,
                    1.0,
                    None,
                    self.compression(),
                );
            }
            if b.resonating && b.resonation < 40 {
                b.resonation += 1;
            } else if b.resonating {
                let shown: Vec<i32> = b.there(g, SHOWN).filter(|m| raider(m)).map(|m| m.entity_id).collect();
                for id in shown {
                    self.add_effect(g, id, GLOWING, 0, 60);
                }
                b.near.clear();
                b.resonating = false;
            }
            // Until it would look around again, it remembers that it has.
            b.shaking || b.resonating || now <= b.searched + BETWEEN_SEARCHES
        });
        bells.append(&mut g.bells);
        g.bells = bells;
    }
}

//! Flying with wings (`LivingEntity.updateFallFlying`).

use super::traits;
use crate::tenant::{ConnectedPlayer, TenantInner, TenantRuntime};
use atomic_world::sculk::Event;

/// Slots of the inventory with something in them that one can glide with (`canGlideUsing`).
fn wings(p: &ConnectedPlayer) -> Vec<usize> {
    let s = &p.inventory.slots;
    let worn = [36 + p.held_slot as usize % 9, 45, 8, 7, 6, 5].into_iter().enumerate();
    let good = |&(k, i): &(usize, usize)| {
        !s[i].is_empty() && traits::has(&s[i], "glider") && traits::equippable(&s[i]).is_some_and(|e| e.slot == k) && !s[i].next_damage_breaks()
    };
    worn.filter(good).map(|w| w.1).collect()
}

/// `Player.canGlide`
pub fn can_glide(p: &ConnectedPlayer) -> bool {
    !p.flying && !p.on_ground && p.riding_vehicle.is_none() && !p.vitals.effects.has(crate::combat::effect_id::LEVITATION) && !wings(p).is_empty()
}

impl TenantRuntime {
    pub(crate) fn tick_gliding(&self, g: &mut TenantInner) {
        let ids: Vec<i32> = g.players.values_mut().filter(|p| p.is_gliding || p.glided > 0).map(|p| p.entity_id).collect();
        for eid in ids {
            let Some(p) = g.players.get_mut(&eid) else { continue };
            if !p.is_gliding || !can_glide(p) {
                (p.is_gliding, p.glided) = (false, 0);
                continue;
            }
            p.glided += 1;
            if p.glided % 10 != 0 {
                continue;
            }
            let (wear, dim) = (p.glided / 10 % 2 == 0 && p.gamemode != 1, p.dimension);
            if wear {
                let l = wings(p);
                let r = g.world_for_mut(dim).rand_u64();
                let slot = l[r as usize % l.len()];
                if let Some(p) = g.players.get_mut(&eid) {
                    p.inventory.slots[slot].apply_durability_damage(1, r);
                }
            }
            g.entity_event(Event::ElytraGlide, eid, eid);
        }
    }
}

//! `Mob.mobInteract`: what happens when a player uses something on a mob.

use super::drops::mob_who;
use crate::mob_ai::{MobExtra, WorldMob};
use crate::tenant::{TenantInner, TenantRuntime};
use atomic_protocol::items::ItemStack;
use atomic_protocol::types::BlockPos;

impl TenantRuntime {
    /// `Shearable.readyForShearing`
    pub(crate) fn can_shear(&self, m: &WorldMob) -> bool {
        let sheared = m.keep.as_ref().is_some_and(|k| k.sheared);
        match m.def().name {
            "sheep" => !m.is_baby && matches!(m.extra, MobExtra::Sheep { sheared: false }),
            "mooshroom" => !m.is_baby,
            "snow_golem" | "bogged" => !sheared,
            _ => false,
        }
    }

    /// `Shearable.shear`; `source` is the category of its sound.
    pub(crate) fn shear(&self, g: &mut TenantInner, id: i32, source: i32, tool: ItemStack, _by: Option<i32>) {
        let Some(i) = g.mobs.iter().position(|m| m.entity_id == id) else { return };
        let m = &g.mobs[i];
        let kind = m.def().name;
        let (dim, at) = (m.dimension, (m.x, m.y, m.z));
        let (_, h, eye) = crate::mob::dims(m);
        let pos = BlockPos::new(at.0.floor() as i32, at.1.floor() as i32, at.2.floor() as i32);
        let drops = self.roll_at(g, &format!("shearing/{kind}"), dim, pos, mob_who(m), tool);
        g.play_sound(dim, at, &format!("entity.{kind}.shear"), source, 1.0, 1.0, None, self.compression());
        match kind {
            "sheep" => g.mobs[i].extra = MobExtra::Sheep { sheared: true },
            "mooshroom" => self.mooshroom_to_cow(g, i),
            _ => g.mobs[i].keep.get_or_insert_with(Default::default).sheared = true,
        }
        let up = match kind {
            "sheep" => 1.0,
            "snow_golem" => eye,
            _ => h,
        };
        for d in drops {
            self.spawn_dropped_item_locked(g, dim, d, at.0, at.1 + up, at.2);
            if kind == "sheep" {
                let w = g.world_for_mut(dim);
                let mut r = || w.rand_f32() as f64;
                let push = [(r() - r()) * 0.1, r() * 0.05, (r() - r()) * 0.1];
                if let Some(e) = g.dropped_items.last_mut() {
                    (e.vx, e.vy, e.vz) = (e.vx + push[0], e.vy + push[1], e.vz + push[2]);
                }
            }
        }
        g.survival_dirty = true;
    }

    /// `MushroomCow.shear`: `convertTo(EntityType.COW)`
    fn mooshroom_to_cow(&self, g: &mut TenantInner, i: usize) {
        let m = &g.mobs[i];
        let (dim, at) = (m.dimension, [m.x, m.y + m.def().height as f64 * 0.5, m.z]);
        let Some(kind) = atomic_data::entity_id_by_name("cow") else { return };
        let mut cow = WorldMob::new(self.alloc_entity_id(), uuid::Uuid::new_v4(), kind, dim, m.x, m.y, m.z);
        (cow.yaw, cow.health, cow.age, cow.ext) = (m.yaw, m.health, m.age, m.ext.clone());
        g.mobs.remove(i);
        self.add_mob(g, cow);
        self.send_particles(g, dim, "explosion", at, 1, [0.0; 3], 0.0);
    }

    /// `Armadillo.brushOffScute`
    pub(crate) fn brush_armadillo(&self, g: &mut TenantInner, id: i32) {
        let Some(m) = g.mobs.iter().find(|m| m.entity_id == id) else { return };
        let (dim, at) = (m.dimension, (m.x, m.y, m.z));
        if let Some(s) = atomic_data::item_id_by_name("armadillo_scute") {
            self.spawn_dropped_item_locked(g, dim, ItemStack::new(s as i32, 1), at.0, at.1, at.2);
        }
        g.play_sound(dim, at, "entity.armadillo.brush", 6, 1.0, 1.0, None, self.compression());
    }
}

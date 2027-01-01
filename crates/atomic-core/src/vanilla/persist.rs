//! Persistence of vanilla entity/world state across hibernation and restarts, stored as SNBT
//! inside the tenant's survival save (so dormant worlds stay a single compact file).

use super::nbt::{parse_snbt_compound, Compound, Tag};
use super::selector::{EntityKind, EntityView};
use crate::tenant::{TenantInner, TenantRuntime};
use atomic_world::{Dimension, DimensionKind, World};
use uuid::Uuid;

/// Serialize every non-player entity as vanilla SNBT (`id`, `saveWithoutId` without defaults,
/// `Dimension`). Passengers are saved with their vehicle.
/// `Dimension` is the one of the first World; where it really is stands next to it.
pub fn snapshot_entities(g: &TenantInner, views: Vec<EntityView>, wanted: impl Fn(World) -> bool) -> Vec<(Dimension, Compound)> {
    // Of all that rides, only mobs know it themselves.
    let rides = |e: &EntityView| e.kind == EntityKind::Mob && g.vehicle_of(e.eid).is_some_and(|v| !g.players.contains_key(&v));
    views
        .into_iter()
        .filter(|e| e.kind != EntityKind::Player && wanted(e.dim.world) && !rides(e))
        .map(|e| {
            let mut c = Compound::new();
            c.put("id", Tag::String(format!("minecraft:{}", e.type_name)));
            c.0.extend(g.entity_nbt(&e, true).0);
            c.put("Dimension", Tag::String(e.dim.kind.registry_name().to_string()));
            (e.dim, c)
        })
        .collect()
}

/// Rebuild entities from a snapshot of one World.
pub fn restore_entities(rt: &TenantRuntime, g: &mut TenantInner, saved: &[String], world: World) {
    for snbt in saved {
        let Ok(c) = parse_snbt_compound(snbt) else { continue };
        let Some(id) = c.get("id").and_then(Tag::as_str) else { continue };
        let dim = c.get("Dimension").and_then(Tag::as_str).and_then(DimensionKind::from_name).unwrap_or_default();
        let dim = world.dimension(dim);
        let pos = match c.get("Pos") {
            Some(Tag::List(l)) if l.len() == 3 => [0, 1, 2].map(|i| l[i].as_f64().unwrap_or(0.0)),
            _ => [0.0; 3],
        };
        let uuid = match c.get("UUID") {
            Some(Tag::IntArray(a)) if a.len() == 4 => Uuid::from_u128(a.iter().fold(0u128, |u, v| u << 32 | *v as u32 as u128)),
            _ => Uuid::new_v4(),
        };
        // Nobody is there to see them yet, and looking who does takes longer with each of them.
        rt.load_entity_quietly(g, id.trim_start_matches("minecraft:"), uuid, dim, pos, &c);
    }
    // Mobs that came after what they shot. Players find theirs when they are back.
    let lost = |a: &crate::mob_ai::ArrowProjectile| if a.shooter_id < 0 { a.owner } else { None };
    if g.arrows.iter().any(|a| lost(a).is_some()) {
        let ids: rustc_hash::FxHashMap<Uuid, i32> = g.mobs.iter().map(|m| (m.uuid, m.entity_id)).collect();
        for a in g.arrows.iter_mut() {
            if let Some(id) = lost(a).and_then(|u| ids.get(&u)) {
                a.shooter_id = *id;
            }
        }
    }
}

/// Restore the data of block entities that has no place of its own.
pub fn restore_block_extras(g: &mut TenantInner, extra: &[(u8, i32, i32, i32, String)], world: World) {
    for (d, x, y, z, snbt) in extra {
        if let Ok(c) = parse_snbt_compound(snbt) {
            let key = crate::worlds::load::key(world, *d, *x, *y, *z);
            if c.get("CookingTimes").is_some() {
                g.campfires.insert(key);
            }
            g.block_entity_extra.insert(key, c);
        }
    }
}

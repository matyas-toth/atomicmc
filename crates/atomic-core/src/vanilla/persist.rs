//! Persistence of vanilla entity/world state across hibernation and restarts, stored as SNBT
//! inside the tenant's survival save (so dormant worlds stay a single compact file).

use super::nbt::{parse_snbt_compound, to_snbt, Compound, Tag};
use super::selector::EntityKind;
use crate::tenant::{TenantInner, TenantRuntime};
use atomic_world::Dimension;
use uuid::Uuid;

/// Serialize every non-player entity as vanilla SNBT (`id`, `saveWithoutId` without defaults,
/// `Dimension`). Passengers are saved with their vehicle.
pub fn snapshot_entities(g: &TenantInner) -> Vec<String> {
    g.entity_views()
        .into_iter()
        .filter(|e| e.kind != EntityKind::Player && g.vehicle_of(e.eid).is_none_or(|v| g.players.contains_key(&v)))
        .map(|e| {
            let mut c = Compound::new();
            c.put("id", Tag::String(format!("minecraft:{}", e.type_name)));
            c.0.extend(g.entity_nbt(&e, true).0);
            c.put("Dimension", Tag::String(e.dim.registry_name().to_string()));
            to_snbt(&Tag::Compound(c))
        })
        .collect()
}

/// Rebuild entities from a snapshot.
pub fn restore_entities(rt: &TenantRuntime, g: &mut TenantInner, saved: &[String]) {
    for snbt in saved {
        let Ok(c) = parse_snbt_compound(snbt) else { continue };
        let Some(id) = c.get("id").and_then(Tag::as_str) else { continue };
        let dim = c.get("Dimension").and_then(Tag::as_str).and_then(Dimension::from_name).unwrap_or(Dimension::Overworld);
        let pos = match c.get("Pos") {
            Some(Tag::List(l)) if l.len() == 3 => [0, 1, 2].map(|i| l[i].as_f64().unwrap_or(0.0)),
            _ => [0.0; 3],
        };
        let uuid = match c.get("UUID") {
            Some(Tag::IntArray(a)) if a.len() == 4 => Uuid::from_u128(a.iter().fold(0u128, |u, v| u << 32 | *v as u32 as u128)),
            _ => Uuid::new_v4(),
        };
        rt.load_entity(g, id.trim_start_matches("minecraft:"), uuid, dim, pos, &c);
    }
}

/// Restore extra block-entity NBT and game rules.
pub fn restore_world_extras(g: &mut TenantInner, be_extra: &[(u8, i32, i32, i32, String)], rules: &[(String, i32)]) {
    for (d, x, y, z, snbt) in be_extra {
        if let Ok(c) = parse_snbt_compound(snbt) {
            g.block_entity_extra
                .insert((Dimension::from_u8(*d), atomic_protocol::types::BlockPos::new(*x, *y, *z)), c);
        }
    }
    g.gamerules.apply_saved(rules);
}

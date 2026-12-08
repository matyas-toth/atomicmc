//! Persistence of vanilla entity/world state across hibernation and restarts, stored as SNBT
//! inside the tenant's survival save (so dormant worlds stay a single compact file).

use atomic_protocol::items::ItemStack;
use atomic_world::Dimension;
use uuid::Uuid;

use super::cmd_data::{apply_mob_nbt, item_from_nbt};
use super::entity_nbt::entity_nbt;
use super::nbt::{parse_snbt_compound, to_snbt, Compound, Tag};
use super::selector::EntityKind;
use crate::mob_ai::{ArrowProjectile, DroppedItemEntity, ProjectileKind, GenericEntity, PrimedTntEntity, VehicleEntity, VehicleKind, WorldMob};
use crate::tenant::TenantInner;

/// Serialize every non-player entity as vanilla SNBT (`id` + `saveWithoutId` + `Dimension`).
pub fn snapshot_entities(g: &TenantInner) -> Vec<String> {
    g.entity_views()
        .into_iter()
        .filter(|e| e.kind != EntityKind::Player)
        .map(|e| {
            let mut c = Compound::new();
            c.put("id", Tag::String(format!("minecraft:{}", e.type_name)));
            for (k, v) in entity_nbt(g, &e).0 {
                c.put(k, v);
            }
            c.put("Dimension", Tag::String(e.dim.registry_name().to_string()));
            to_snbt(&Tag::Compound(c))
        })
        .collect()
}

fn read_vec3(c: &Compound, key: &str) -> (f64, f64, f64) {
    match c.get(key) {
        Some(Tag::List(l)) if l.len() == 3 => (
            l[0].as_f64().unwrap_or(0.0),
            l[1].as_f64().unwrap_or(0.0),
            l[2].as_f64().unwrap_or(0.0),
        ),
        _ => (0.0, 0.0, 0.0),
    }
}

fn read_uuid(c: &Compound) -> Uuid {
    match c.get("UUID") {
        Some(Tag::IntArray(a)) if a.len() == 4 => {
            let v = ((a[0] as u32 as u128) << 96) | ((a[1] as u32 as u128) << 64) | ((a[2] as u32 as u128) << 32) | (a[3] as u32 as u128);
            Uuid::from_u128(v)
        }
        _ => Uuid::new_v4(),
    }
}

/// Rebuild entities from a snapshot; `alloc` hands out fresh network entity ids.
pub fn restore_entities(g: &mut TenantInner, saved: &[String], mut alloc: impl FnMut() -> i32) {
    for snbt in saved {
        let Ok(c) = parse_snbt_compound(snbt) else { continue };
        let Some(id) = c.get("id").and_then(Tag::as_str) else { continue };
        let name = id.strip_prefix("minecraft:").unwrap_or(id).to_string();
        let dim = c
            .get("Dimension")
            .and_then(Tag::as_str)
            .and_then(Dimension::from_name)
            .unwrap_or(Dimension::Overworld);
        let pos = read_vec3(&c, "Pos");
        let uuid = read_uuid(&c);
        let rot = match c.get("Rotation") {
            Some(Tag::List(l)) if l.len() == 2 => (l[0].as_f64().unwrap_or(0.0) as f32, l[1].as_f64().unwrap_or(0.0) as f32),
            _ => (0.0, 0.0),
        };
        let eid = alloc();
        match name.as_str() {
            "item" => {
                let stack = c.get("Item").and_then(Tag::as_compound).and_then(item_from_nbt).unwrap_or(ItemStack::EMPTY);
                if stack.is_empty() {
                    continue;
                }
                g.dropped_items.push(DroppedItemEntity {
                    entity_id: eid,
                    uuid,
                    dimension: dim,
                    item: stack,
                    x: pos.0,
                    y: pos.1,
                    z: pos.2,
                    pickup_delay: c.get("PickupDelay").and_then(Tag::as_f64).unwrap_or(0.0) as u16,
                    age_ticks: c.get("Age").and_then(Tag::as_f64).unwrap_or(0.0) as u16,
                    vx: read_vec3(&c, "Motion").0,
                    vy: read_vec3(&c, "Motion").1,
                    vz: read_vec3(&c, "Motion").2,
                    on_ground: false,
                    tick_count: 0,
                    in_water: false,
                    water_h: 0.0,
                    lava_h: 0.0,
                });
            }
            "tnt" => g.primed_tnts.push(PrimedTntEntity {
                entity_id: eid,
                uuid,
                dimension: dim,
                x: pos.0,
                y: pos.1,
                z: pos.2,
                fuse_ticks: c.get("fuse").and_then(Tag::as_f64).unwrap_or(80.0) as u16,
                vx: read_vec3(&c, "Motion").0,
                vy: read_vec3(&c, "Motion").1,
                vz: read_vec3(&c, "Motion").2,
                on_ground: c.get("OnGround").and_then(Tag::as_f64).is_some_and(|v| v != 0.0),
            }),
            "falling_block" => {
                let m = read_vec3(&c, "Motion");
                let Some(state) = c.get("BlockState").and_then(Tag::as_compound).and_then(super::entity_nbt::block_state_from_nbt) else {
                    continue;
                };
                g.falling_blocks.push(crate::mob_ai::FallingBlockEntity {
                    entity_id: eid,
                    uuid,
                    dimension: dim,
                    x: pos.0,
                    y: pos.1,
                    z: pos.2,
                    vx: m.0,
                    vy: m.1,
                    vz: m.2,
                    state,
                    time: c.get("Time").and_then(Tag::as_f64).unwrap_or(0.0) as u32,
                    on_ground: false,
                    drop_item: c.get("DropItem").and_then(Tag::as_f64).is_none_or(|v| v != 0.0),
                });
            }
            "experience_orb" => {
                let m = read_vec3(&c, "Motion");
                let geti = |k: &str, d: f64| c.get(k).and_then(Tag::as_f64).unwrap_or(d);
                g.xp_orbs.push(crate::mob_ai::ExperienceOrbEntity {
                    entity_id: eid,
                    uuid,
                    dimension: dim,
                    x: pos.0,
                    y: pos.1,
                    z: pos.2,
                    vx: m.0,
                    vy: m.1,
                    vz: m.2,
                    value: geti("Value", 0.0) as i32,
                    count: (geti("Count", 1.0) as i32).max(1),
                    age: geti("Age", 0.0) as i16,
                    health: geti("Health", 5.0) as i16,
                    tick_count: 0,
                    on_ground: false,
                    following: None,
                });
            }
            n if ProjectileKind::for_summon(n).is_some() => {
                let (kind, damage) = ProjectileKind::for_summon(n).unwrap();
                let m = read_vec3(&c, "Motion");
                g.arrows.push(ArrowProjectile {
                    entity_id: eid,
                    uuid,
                    shooter_id: -1,
                    dimension: dim,
                    kind,
                    x: pos.0,
                    y: pos.1,
                    z: pos.2,
                    vx: m.0,
                    vy: m.1,
                    vz: m.2,
                    damage: c.get("damage").and_then(Tag::as_f64).map_or(damage, |d| d as f32),
                    age_ticks: 0,
                    in_ground: c.get("inGround").and_then(Tag::as_f64).is_some_and(|v| v != 0.0),
                    life: c.get("life").and_then(Tag::as_f64).unwrap_or(0.0) as u16,
                    last_state: 0,
                });
            }
            n => {
                let Some(etype) = atomic_data::entity_id_by_name(n) else { continue };
                let def = atomic_data::entity_def(etype);
                let is_vehicle = n.ends_with("_boat") || n.ends_with("_raft") || matches!(n, "minecart" | "chest_minecart" | "hopper_minecart");
                if is_vehicle {
                    let kind = match n {
                        "minecart" => VehicleKind::Minecart,
                        "chest_minecart" => VehicleKind::ChestMinecart,
                        "hopper_minecart" => VehicleKind::HopperMinecart,
                        _ => VehicleKind::Boat,
                    };
                    let container = matches!(kind, VehicleKind::ChestMinecart | VehicleKind::HopperMinecart)
                        .then(|| Box::new([ItemStack::EMPTY; 27]));
                    g.vehicles.push(VehicleEntity {
                        entity_id: eid,
                        uuid,
                        entity_type_id: etype,
                        kind,
                        dimension: dim,
                        x: pos.0,
                        y: pos.1,
                        z: pos.2,
                        yaw: rot.0,
                        pitch: rot.1,
                        vx: 0.0,
                        vy: 0.0,
                        vz: 0.0,
                        passenger_eid: None,
                        container,
                    });
                } else if def.is_some_and(|d| d.flags & atomic_data::entity_flags::MOB != 0) {
                    let mut mob = WorldMob::new(eid, uuid, etype, dim, pos.0, pos.1, pos.2);
                    apply_mob_nbt(&mut mob, &c);
                    g.mobs.push(mob);
                } else {
                    let mut extra = c.clone();
                    for k in ["id", "Pos", "Motion", "Rotation", "UUID", "Dimension", "fall_distance", "Fire", "Air", "OnGround", "Invulnerable", "PortalCooldown"] {
                        extra.remove(k);
                    }
                    g.generic_entities.push(GenericEntity {
                        entity_id: eid,
                        uuid,
                        entity_type_id: etype,
                        dimension: dim,
                        x: pos.0,
                        y: pos.1,
                        z: pos.2,
                        yaw: rot.0,
                        pitch: rot.1,
                        nbt: (!extra.is_empty()).then(|| Box::new(extra)),
                    });
                }
            }
        }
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

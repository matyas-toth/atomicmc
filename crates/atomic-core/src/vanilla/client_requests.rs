//! Smaller things clients ask for: picking what they look at, going to somebody as a spectator,
//! paddles, and the data of what is under the crosshair.

use super::entity_nbt::be_nbt;
use super::nbt::{Compound, Tag};
use super::player_move::send_teleport;
use crate::tenant::{TenantInner, TenantRuntime};
use atomic_data::block_state::get_property;
use atomic_data::{is_instance, BlockClass as C};
use atomic_protocol::ids::play_cb;
use atomic_protocol::items::ItemStack;
use atomic_protocol::packets::encode_set_held_slot;
use atomic_protocol::types::{build_packet, BlockPos};
use crate::worlds::config::Spot;
use atomic_plugin_api::TeleportCause;
use uuid::Uuid;

fn one(name: &str) -> ItemStack {
    atomic_data::item_id_by_name(name).map_or(ItemStack::EMPTY, |i| ItemStack::new(i as i32, 1))
}

/// `BlockBehaviour.getCloneItemStack`
fn clone_item(st: u16) -> ItemStack {
    let d = atomic_data::block_def_for_state(st);
    let name = d.name;
    if name == "light" {
        let mut s = one(name);
        s.set_component("block_state", &format!("{{\"level\":\"{}\"}}", get_property(st, "level").unwrap_or("15")));
        return s;
    }
    let other = match name {
        "bamboo_sapling" => "bamboo",
        "big_dripleaf_stem" => "big_dripleaf",
        "cave_vines" | "cave_vines_plant" => "glow_berries",
        "wheat" => "wheat_seeds",
        "carrots" => "carrot",
        "potatoes" => "potato",
        "beetroots" => "beetroot_seeds",
        "torchflower_crop" => "torchflower_seeds",
        "pitcher_crop" => "pitcher_pod",
        "melon_stem" | "attached_melon_stem" => "melon_seeds",
        "pumpkin_stem" | "attached_pumpkin_stem" => "pumpkin_seeds",
        "nether_wart" => "nether_wart",
        "sweet_berry_bush" => "sweet_berries",
        "cocoa" => "cocoa_beans",
        "tall_seagrass" => "seagrass",
        "kelp_plant" => "kelp",
        "weeping_vines_plant" => "weeping_vines",
        "twisting_vines_plant" => "twisting_vines",
        "piston_head" if get_property(st, "type") == Some("sticky") => "sticky_piston",
        "piston_head" => "piston",
        "end_gateway" | "end_portal" | "nether_portal" | "frosted_ice" | "moving_piston" => return ItemStack::EMPTY,
        _ if name.ends_with("candle_cake") => "cake",
        _ if is_instance(st, C::FlowerPotBlock) && name != "flower_pot" => {
            let n = name.trim_start_matches("potted_");
            return one(if n.ends_with("azalea_bush") { n.trim_end_matches("_bush") } else { n });
        }
        _ => {
            return if d.item_id == 0 { ItemStack::EMPTY } else { ItemStack::new(d.item_id as i32, 1) };
        }
    };
    one(other)
}

impl TenantRuntime {
    /// `handlePickItemFromBlock`
    pub fn handle_pick_block(&self, eid: i32, pos: BlockPos, _data: bool) {
        let g = &mut *self.inner.lock();
        let Some(p) = g.players.get(&eid) else { return };
        let eye = [p.x, p.y + super::player_move::dims(p).2, p.z];
        let range = super::living::player_attribute(p, "block_interaction_range") + 1.0;
        let d = |v: f64, lo: i32| (lo as f64 - v).max(v - lo as f64 - 1.0).max(0.0);
        if d(eye[0], pos.x).powi(2) + d(eye[1], pos.y).powi(2) + d(eye[2], pos.z).powi(2) >= range * range {
            return;
        }
        let dim = p.dimension;
        let st = g.world_for_mut(dim).get_block(pos);
        let mut s = clone_item(st);
        if is_instance(st, C::BannerBlock) || is_instance(st, C::WallBannerBlock) {
            // It comes with its patterns.
            let extra = g.block_entity_extra.get(&(dim, pos)).cloned();
            let d = super::drops::Drop { be: None, extra: extra.as_ref(), ..super::drops::Drop::plain(st) };
            s = self.block_drops(g, dim, pos, &d).first().copied().unwrap_or(s);
        }
        self.pick(g, eid, s);
    }

    /// `handlePickItemFromEntity`
    pub fn handle_pick_entity(&self, eid: i32, id: i32) {
        let g = &mut *self.inner.lock();
        let Some(p) = g.players.get(&eid) else { return };
        let (dim, eye) = (p.dimension, [p.x, p.y + super::player_move::dims(p).2, p.z]);
        let range = super::living::player_attribute(p, "entity_interaction_range") + 3.0;
        let Some(v) = g.entity_view(id).filter(|v| v.dim == dim) else { return };
        let t = &super::entity_data::VANILLA_ENTITY_TYPES[atomic_data::entity_id_by_name(v.type_name).unwrap_or(0) as usize];
        let b = atomic_world::physics::Aabb::of_entity(v.pos.0, v.pos.1, v.pos.2, t.width as f64, t.height as f64);
        let d: f64 = (0..3).map(|k| (b.min[k] - eye[k]).max(eye[k] - b.max[k]).max(0.0).powi(2)).sum();
        if d >= range * range {
            return;
        }
        let s = match v.type_name {
            "item_frame" | "glow_item_frame" => {
                let n = g.generic_entities.iter().find(|e| e.entity_id == id).and_then(|e| e.nbt.as_deref());
                let inside = n.and_then(|n| n.get("Item")).and_then(Tag::as_compound).and_then(super::cmd_data::item_from_nbt);
                inside.filter(|s| !s.is_empty()).unwrap_or(one(v.type_name))
            }
            "leash_knot" => one("lead"),
            "spawner_minecart" => one("minecart"),
            "end_crystal" | "armor_stand" | "painting" => one(v.type_name),
            n if n.ends_with("minecart") || n.ends_with("_boat") || n.ends_with("_raft") => one(n),
            n => one(&format!("{n}_spawn_egg")),
        };
        self.pick(g, eid, s);
    }

    /// `tryPickItem`
    fn pick(&self, g: &mut TenantInner, eid: i32, s: ItemStack) {
        if s.is_empty() {
            return;
        }
        let comp = self.compression();
        let Some(p) = g.players.get_mut(&eid) else { return };
        // `Inventory.items`: the hotbar first, then the rows above it
        let at = |i: usize| if i < 9 { 36 + i } else { i };
        let inv = &mut p.inventory.slots;
        let held = p.held_slot as usize % 9;
        let found = (0..36).find(|i| !inv[at(*i)].is_empty() && inv[at(*i)].can_stack_with(&s));
        let ring = |f: &dyn Fn(usize) -> bool| (0..9).map(|i| (held + i) % 9).find(|i| f(*i));
        let target = match found.filter(|i| *i < 9) {
            Some(i) => i,
            None => ring(&|i| inv[at(i)].is_empty()).or_else(|| ring(&|i| inv[at(i)].enchant_bits == 0)).unwrap_or(held),
        };
        match found {
            Some(i) if i < 9 => {}
            Some(i) => inv.swap(at(i), at(target)),
            None if p.gamemode == 1 => {
                if !inv[at(target)].is_empty() {
                    if let Some(free) = (0..36).find(|i| inv[at(*i)].is_empty()) {
                        inv[at(free)] = inv[at(target)];
                    }
                }
                inv[at(target)] = s;
            }
            None => {}
        }
        if found.is_some() || p.gamemode == 1 {
            p.held_slot = target as u8;
        }
        let _ = p.tx.try_send(encode_set_held_slot(p.held_slot as i8, comp));
        g.survival_dirty = true;
    }

    /// `handleTeleportToEntityPacket`
    pub fn handle_spectate(&self, eid: i32, who: Uuid) {
        let g = &mut *self.inner.lock();
        if g.players.get(&eid).is_none_or(|p| p.gamemode != 3) {
            return;
        }
        let Some(v) = g.entity_view_by_uuid(who) else { return };
        let rot = match g.players.get(&v.eid) {
            Some(p) => (p.yaw, p.pitch),
            None => g.rotation(v.eid),
        };
        let at = [v.pos.0, v.pos.1, v.pos.2];
        if !self.may_teleport(g, eid, v.dim, Spot::of(at, rot), TeleportCause::Spectate) {
            return;
        }
        if g.players[&eid].dimension == v.dim {
            if let Some(p) = g.players.get_mut(&eid) {
                send_teleport(p, at, rot, 0, self.compression());
            }
            self.follow_player(g, eid);
        } else {
            self.change_dimension(g, eid, v.dim, at, rot, 0);
        }
    }

    /// `handleBlockEntityTagQuery`, `handleEntityTagQuery`
    pub fn handle_tag_query(&self, eid: i32, transaction: i32, block: Option<BlockPos>, entity: Option<i32>) {
        let g = &mut *self.inner.lock();
        let Some(p) = g.players.get(&eid).filter(|_| g.allows(eid, crate::permissions::GAME_MASTER)) else { return };
        let found: Option<Compound> = match (block, entity) {
            (Some(pos), _) => be_nbt(g, p.dimension, pos).map(|mut c| {
                c.0.retain(|(k, _)| !matches!(k.as_str(), "id" | "x" | "y" | "z"));
                c
            }),
            (_, Some(id)) => match g.entity_view(id) {
                Some(v) => Some(g.entity_nbt(&v, false)),
                None => return,
            },
            _ => None,
        };
        let pkt = build_packet(play_cb::TAG_QUERY, self.compression(), |w| {
            w.write_varint(transaction);
            match &found {
                Some(c) => {
                    let mut b = vec![10];
                    Tag::Compound(c.clone()).write_payload(&mut b);
                    w.write_bytes(&b);
                }
                None => w.write_u8(0),
            }
        });
        let _ = p.tx.try_send(pkt);
    }

    /// `handlePaddleBoat`
    pub fn handle_paddle(&self, eid: i32, left: bool, right: bool) {
        let g = &mut *self.inner.lock();
        let Some(v) = g.vehicle_of(eid).filter(|v| g.riding.passengers(*v).first() == Some(&eid)) else { return };
        if let Some(b) = g.vehicles.iter_mut().find(|b| b.entity_id == v && b.kind == crate::mob_ai::VehicleKind::Boat) {
            b.phys.paddles = [left, right];
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_block_is_picked_as() {
        let of = |n: &str| {
            let s = clone_item(atomic_data::default_state_by_name(n).unwrap());
            if s.is_empty() { "" } else { atomic_protocol::items::item_name(s.item_id) }
        };
        for (b, i) in [
            ("wall_torch", "torch"),
            ("potted_fern", "fern"),
            ("potted_azalea_bush", "azalea"),
            ("wheat", "wheat_seeds"),
            ("redstone_wire", "redstone"),
            ("tripwire", "string"),
            ("water_cauldron", "cauldron"),
            ("piston_head", "piston"),
            ("oak_wall_sign", "oak_sign"),
            ("red_candle_cake", "cake"),
            ("nether_portal", ""),
            ("water", ""),
            ("oak_log", "oak_log"),
        ] {
            assert_eq!(of(b), i, "{b}");
        }
    }
}

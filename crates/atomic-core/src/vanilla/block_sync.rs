//! `ChunkHolder.broadcastChanges`: block changes collected during a tick go out once, per section,
//! to the players who have the chunk.

use super::entity_nbt::be_nbt;
use super::nbt::{Compound, Tag};
use crate::tenant::{ConnectedPlayer, TenantInner, TenantRuntime};
use atomic_protocol::packets::*;
use atomic_protocol::types::BlockPos;
use atomic_world::{ChunkPos, Dimension};
use bytes::Bytes;
use rustc_hash::FxHashMap;

/// Changed blocks (`x << 8 | z << 4 | y`) by dimension and section.
pub type Changed = FxHashMap<(Dimension, i32, i32, i32), Vec<u16>>;

pub(crate) fn has_chunk(p: &ConnectedPlayer, c: ChunkPos) -> bool {
    p.loaded_chunks.contains(&c) && !p.chunk_sender.waiting.contains(&c) && !p.chunk_sender.pending.contains(&c)
}

/// `BlockEntity.getUpdateTag` of the types that have an update packet.
fn update_tag(g: &TenantInner, dim: Dimension, pos: BlockPos, state: u16) -> Option<Compound> {
    let name = atomic_data::block_def_for_state(state).name;
    let keys: Option<&[&str]> = match name {
        n if n.ends_with("_sign") || n.ends_with("_banner") || n.ends_with("_skull") || n.ends_with("_head") => None,
        n if n.ends_with("_bed") => Some(&[]),
        "beacon" | "conduit" | "creaking_heart" | "end_gateway" | "jigsaw" | "structure_block" | "test_block" => None,
        "spawner" => None,
        "suspicious_sand" | "suspicious_gravel" => Some(&["item"]),
        "campfire" | "soul_campfire" => Some(&["Items"]),
        "decorated_pot" => Some(&["sherds"]),
        "trial_spawner" if atomic_data::block_state::get_property(state, "trial_spawner_state") == Some("active") => {
            Some(&["spawn_data", "next_mob_spawns_at"])
        }
        "trial_spawner" => Some(&["spawn_data"]),
        "vault" => Some(&["shared_data"]),
        _ => return None,
    };
    let mut c = be_nbt(g, dim, pos)?;
    ["id", "x", "y", "z", "components", "SpawnPotentials"].iter().for_each(|k| {
        c.remove(k);
    });
    if let Some(keys) = keys {
        c.0.retain(|(k, _)| keys.contains(&k.as_str()));
    }
    if let Some(face) = g.block_entities.brushing.get(&(dim, pos)).and_then(|b| b.face) {
        c.put("hit_direction", Tag::Int(face as i32));
    }
    Some(c)
}

fn update_packet(g: &TenantInner, dim: Dimension, pos: BlockPos, state: u16, comp: Option<usize>) -> Option<Bytes> {
    let ty = atomic_world::wire::block_entity_type(state)?;
    let tag = Tag::Compound(update_tag(g, dim, pos, state)?);
    let mut b = Vec::new();
    tag.write_payload(&mut b);
    Some(encode_block_entity_data(pos, ty, &b, comp))
}

/// Block entity data clients need along with freshly sent chunks.
pub fn chunk_block_entities(g: &TenantInner, dim: Dimension, chunks: &[ChunkPos], comp: Option<usize>) -> Vec<Bytes> {
    let Some(w) = g.world_for(dim) else { return Vec::new() };
    let beacons = g
        .block_entities
        .iter()
        .filter(|(_, b)| matches!(b, crate::inventory::BlockEntityState::Beacon(_)))
        .map(|(k, _)| k);
    g.block_entity_extra
        .keys()
        .chain(beacons)
        .filter(|(d, p)| *d == dim && chunks.contains(&ChunkPos::from_block(p.x, p.z)))
        .filter_map(|(_, p)| update_packet(g, dim, *p, w.get_block(*p), comp))
        .collect()
}

impl TenantInner {
    /// `ServerChunkCache.blockChanged`
    pub fn block_changed(&mut self, dim: Dimension, pos: BlockPos) {
        let l = self.changed.entry((dim, pos.x >> 4, pos.y >> 4, pos.z >> 4)).or_default();
        let at = ((pos.x & 15) << 8 | (pos.z & 15) << 4 | (pos.y & 15)) as u16;
        if l.last() != Some(&at) {
            l.push(at);
        }
    }
}

impl TenantRuntime {
    /// Send every block change since the last call.
    /// `ChunkHolder.broadcastChanges`: clients work out light themselves, except in chunks whose
    /// neighbours they do not have.
    fn flush_light(&self, g: &mut TenantInner, dim: Dimension) {
        let w = g.world_for_mut(dim);
        let changed = w.update_light();
        for (c, layers) in changed {
            let light = g.world_for_mut(dim).chunk_light(c);
            let mut pkt = None;
            for p in g.players.values().filter(|p| p.dimension == dim && has_chunk(p, c)) {
                let inside = (-1..=1).all(|x| (-1..=1).all(|z| p.loaded_chunks.contains(&ChunkPos::new(c.x + x, c.z + z))));
                if !inside {
                    let pkt = pkt.get_or_insert_with(|| atomic_world::wire::encode_light_update(c, &light, layers, self.compression()));
                    let _ = p.tx.try_send(pkt.clone());
                }
            }
        }
    }

    pub(crate) fn flush_blocks(&self, g: &mut TenantInner) {
        for dim in [Dimension::Overworld, Dimension::TheNether, Dimension::TheEnd] {
            if g.world_for(dim).is_some_and(|w| !w.unlit.is_empty()) {
                self.flush_light(g, dim);
            }
        }
        if g.changed.is_empty() {
            return;
        }
        let comp = self.compression();
        let changed = std::mem::take(&mut g.changed);
        for ((dim, sx, sy, sz), mut at) in changed {
            let chunk = ChunkPos::new(sx, sz);
            let seen: Vec<&ConnectedPlayer> = g.players.values().filter(|p| p.dimension == dim && has_chunk(p, chunk)).collect();
            let Some(w) = g.world_for(dim).filter(|_| !seen.is_empty()) else { continue };
            at.sort_unstable();
            at.dedup();
            let pos = |a: u16| BlockPos::new(sx << 4 | (a >> 8) as i32, sy << 4 | (a & 15) as i32, sz << 4 | (a >> 4 & 15) as i32);
            let blocks: Vec<(u16, u16)> = at.iter().map(|a| (*a, w.get_block(pos(*a)))).collect();
            let mut out = vec![match blocks[..] {
                [(a, st)] => encode_block_update(pos(a), st as i32, comp),
                _ => encode_section_blocks((sx, sy, sz), &blocks, comp),
            }];
            out.extend(blocks.iter().filter_map(|(a, st)| update_packet(g, dim, pos(*a), *st, comp)));
            for p in seen {
                for b in &out {
                    let _ = p.tx.try_send(b.clone());
                }
            }
        }
    }
}

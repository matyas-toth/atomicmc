//! `ClientboundLevelChunkWithLightPacket` and light update encoding.

use crate::lighting::ChunkLight;
use crate::section::ChunkSection;
use crate::source::{BaseChunk, Heightmaps};
use crate::{ChunkPos, Dimension};
use atomic_protocol::packets::write_chunk_header;
use atomic_protocol::types::{BlockPos, PacketWriter};
use bytes::Bytes;
use std::sync::{Arc, OnceLock};

/// Network id of the block entity type of a state.
pub fn block_entity_type(state: u16) -> Option<u8> {
    static T: OnceLock<Vec<u8>> = OnceLock::new();
    let t = T.get_or_init(|| {
        let mut v = vec![u8::MAX; atomic_data::NUM_BLOCKS];
        for (name, ty) in atomic_data::BLOCK_ENTITY_BLOCKS {
            if let Some(b) = atomic_data::block_id_by_name(name) {
                v[b as usize] = ty;
            }
        }
        v
    });
    let ty = t[atomic_data::state_to_block_id(state) as usize];
    (ty != u8::MAX).then_some(ty)
}

/// Block entities of a finished chunk: `(position, type id)`, bottom up.
pub fn block_entities(pos: ChunkPos, min_y: i32, sections: &[Arc<ChunkSection>]) -> Vec<(BlockPos, u8)> {
    let mut out = Vec::new();
    for (i, s) in sections.iter().enumerate() {
        if !s.any_state(|st| block_entity_type(st).is_some()) {
            continue;
        }
        for (k, st) in s.to_dense().into_iter().enumerate() {
            if let Some(ty) = block_entity_type(st) {
                let (x, y, z) = ((k & 15) as i32, (k >> 8) as i32, (k >> 4 & 15) as i32);
                out.push((BlockPos::new(pos.x * 16 + x, min_y + i as i32 * 16 + y, pos.z * 16 + z), ty));
            }
        }
    }
    out
}

/// Client data of a generated spawner (`BaseSpawner` update tag): the mob spinning inside.
fn write_spawner_tag(w: &mut PacketWriter, nbt: &str) -> bool {
    let Some(mob) = nbt.split("entity:{id:\"").nth(1).and_then(|s| s.split('"').next()) else { return false };
    let name = |w: &mut PacketWriter, ty: u8, n: &str| {
        w.write_u8(ty);
        w.write_bytes(&(n.len() as u16).to_be_bytes());
        w.write_bytes(n.as_bytes());
    };
    w.write_u8(10);
    name(w, 10, "SpawnData");
    name(w, 10, "entity");
    name(w, 8, "id");
    w.write_bytes(&(mob.len() as u16).to_be_bytes());
    w.write_bytes(mob.as_bytes());
    w.write_bytes(&[0, 0, 0]);
    true
}

fn write_heightmap(w: &mut PacketWriter, id: i32, h: &[i16; 256], min_y: i32) {
    // 9 bits per column for every vanilla dimension height, 7 columns per long.
    let mut longs = [0u64; 37];
    for (i, v) in h.iter().enumerate() {
        longs[i / 7] |= ((*v as i32 - min_y) as u64 & 0x1FF) << (i % 7 * 9);
    }
    w.write_varint(id);
    w.write_varint(37);
    for l in longs {
        w.write_u64(l);
    }
}

/// Everything a chunk packet shows.
pub struct ChunkView<'a> {
    pub dim: Dimension,
    pub pos: ChunkPos,
    pub sections: &'a [Arc<ChunkSection>],
    pub heights: &'a Heightmaps,
    /// Generated data behind the sections (spawner contents).
    pub base: Option<&'a BaseChunk>,
    pub light: &'a ChunkLight,
    /// Light layers to send.
    pub stored: u32,
}

pub fn encode_chunk(v: &ChunkView, compression: Option<usize>) -> Bytes {
    let min_y = v.dim.min_y();
    let mut body = PacketWriter::with_capacity(16_000);
    for s in v.sections {
        s.encode_wire(&mut body);
    }
    let mut w = PacketWriter::with_capacity(body.buf.len() + 16_000);
    write_chunk_header(&mut w, v.pos.x, v.pos.z);
    w.write_varint(3);
    write_heightmap(&mut w, 1, &v.heights.world_surface, min_y);
    write_heightmap(&mut w, 4, &v.heights.motion_blocking, min_y);
    write_heightmap(&mut w, 5, &v.heights.motion_blocking_no_leaves, min_y);
    w.write_varint(body.buf.len() as i32);
    w.write_bytes(&body.buf);

    let entities = block_entities(v.pos, min_y, v.sections);
    let spawner = atomic_data::BLOCK_ENTITY_TYPES.iter().position(|t| *t == "mob_spawner").unwrap() as u8;
    w.write_varint(entities.len() as i32);
    for (p, ty) in entities {
        w.write_u8(((p.x & 15) << 4 | (p.z & 15)) as u8);
        w.write_i16(p.y as i16);
        w.write_varint(ty as i32);
        let done = ty == spawner
            && v.base.and_then(|b| b.block_entity(p)).is_some_and(|b| write_spawner_tag(&mut w, &b.nbt));
        if !done {
            w.write_u8(0); // no tag
        }
    }
    v.light.write_wire(&mut w, v.stored, v.stored);
    w.frame(compression)
}

pub fn encode_light_update(pos: ChunkPos, light: &ChunkLight, layers: (u32, u32), compression: Option<usize>) -> Bytes {
    atomic_protocol::types::build_packet(atomic_protocol::ids::play_cb::LIGHT_UPDATE, compression, |w| {
        w.write_varint(pos.x);
        w.write_varint(pos.z);
        light.write_wire(w, layers.0, layers.1);
    })
}

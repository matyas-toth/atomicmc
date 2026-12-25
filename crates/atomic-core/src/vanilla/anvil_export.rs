//! Vanilla Anvil (`.mca`) export of one tenant, triggered by `save-all` / `stop`.
//!
//! Layout mirrors a Bukkit/Paper server directory so external tools (and the parity harness)
//! read AtomicMC worlds exactly like Paper's: `world/`, `world_nether/DIM-1/`,
//! `world_the_end/DIM1/`, each with `region/r.x.z.mca` (blocks + `block_entities`) and
//! `entities/r.x.z.mca`.

use std::collections::BTreeMap;
use std::path::Path;

use atomic_protocol::types::BlockPos;
use atomic_world::mca::{build_region_file, encode_chunk_anvil_nbt_with_extra, MC_1_21_8_DATA_VERSION};
use atomic_world::{ChunkPos, Dimension};

use super::entity_nbt::{block_entity_nbt, entity_nbt};
use super::nbt::{encode_root, write_named, Compound, Tag};
use super::selector::EntityKind;
use crate::tenant::{TenantInner, TenantRuntime};

fn dim_dir(root: &Path, dim: Dimension) -> std::path::PathBuf {
    match dim {
        Dimension::Overworld => root.join("world"),
        Dimension::TheNether => root.join("world_nether").join("DIM-1"),
        Dimension::TheEnd => root.join("world_the_end").join("DIM1"),
    }
}

/// Block entity type id for the block at a block-entity position.
fn block_entity_id(state: u16) -> String {
    let name = atomic_data::block_def_for_state(state).name;
    if name.ends_with("shulker_box") {
        "minecraft:shulker_box".into()
    } else {
        format!("minecraft:{name}")
    }
}

impl TenantRuntime {
    /// Export this tenant's worlds to `root` (a per-tenant server directory).
    pub fn export_anvil(&self, root: &Path) -> std::io::Result<usize> {
        let g = self.inner.lock();
        export_inner(&g, root)
    }
}

fn export_inner(g: &TenantInner, root: &Path) -> std::io::Result<usize> {
    let mut files = 0usize;
    let views = g.entity_views();
    for dim in [Dimension::Overworld, Dimension::TheNether, Dimension::TheEnd] {
        let Some(world) = g.world_for(dim) else { continue };
        let base = dim_dir(root, dim);

        // Chunk set: modified chunks + chunks holding block entities.
        let mut chunk_bes: BTreeMap<(i32, i32), Vec<Tag>> = BTreeMap::new();
        for (&(bdim, pos), be) in g.block_entities.iter() {
            if bdim != dim {
                continue;
            }
            let mut c = block_entity_nbt(be);
            if let Some(extra) = g.block_entity_extra.get(&(bdim, pos)) {
                for (k, v) in &extra.0 {
                    c.put(k.clone(), v.clone());
                }
            }
            c.put("id", Tag::String(block_entity_id(world.get_block(pos))));
            c.put("x", Tag::Int(pos.x));
            c.put("y", Tag::Int(pos.y));
            c.put("z", Tag::Int(pos.z));
            c.put("components", Tag::Compound(Compound::new()));
            c.put("keepPacked", Tag::Byte(0));
            chunk_bes.entry((pos.x.div_euclid(16), pos.z.div_euclid(16))).or_default().push(Tag::Compound(c));
        }
        let mut chunks: BTreeMap<(i32, i32), ()> = world.chunks.keys().map(|c| ((c.x, c.z), ())).collect();
        for k in chunk_bes.keys() {
            chunks.insert(*k, ());
        }

        let mut regions: BTreeMap<(i32, i32), Vec<(ChunkPos, Vec<u8>)>> = BTreeMap::new();
        for &(cx, cz) in chunks.keys() {
            let mut extra = Vec::new();
            let bes = chunk_bes.remove(&(cx, cz)).unwrap_or_default();
            write_named("block_entities", &Tag::List(bes), &mut extra);
            let cpos = ChunkPos { x: cx, z: cz };
            let nbt = encode_chunk_anvil_nbt_with_extra(world, cpos, &extra);
            regions.entry((cx.div_euclid(32), cz.div_euclid(32))).or_default().push((cpos, nbt));
        }
        if !regions.is_empty() {
            std::fs::create_dir_all(base.join("region"))?;
        }
        for ((rx, rz), payloads) in regions {
            std::fs::write(base.join("region").join(format!("r.{rx}.{rz}.mca")), build_region_file(payloads))?;
            files += 1;
        }

        // Entities (players are saved separately, as in vanilla).
        let mut ent_chunks: BTreeMap<(i32, i32), Vec<Tag>> = BTreeMap::new();
        for e in views.iter().filter(|e| e.dim == dim && e.kind != EntityKind::Player) {
            let mut c = Compound::new();
            c.put("id", Tag::String(format!("minecraft:{}", e.type_name)));
            for (k, v) in entity_nbt(g, e).0 {
                c.put(k, v);
            }
            let key = ((e.pos.0.floor() as i32).div_euclid(16), (e.pos.2.floor() as i32).div_euclid(16));
            ent_chunks.entry(key).or_default().push(Tag::Compound(c));
        }
        let mut ent_regions: BTreeMap<(i32, i32), Vec<(ChunkPos, Vec<u8>)>> = BTreeMap::new();
        for ((cx, cz), ents) in ent_chunks {
            let mut root_c = Compound::new();
            root_c.put("DataVersion", Tag::Int(MC_1_21_8_DATA_VERSION));
            root_c.put("Position", Tag::IntArray(vec![cx, cz]));
            root_c.put("Entities", Tag::List(ents));
            ent_regions
                .entry((cx.div_euclid(32), cz.div_euclid(32)))
                .or_default()
                .push((ChunkPos { x: cx, z: cz }, encode_root(&root_c)));
        }
        if !ent_regions.is_empty() {
            std::fs::create_dir_all(base.join("entities"))?;
        }
        for ((rx, rz), payloads) in ent_regions {
            std::fs::write(base.join("entities").join(format!("r.{rx}.{rz}.mca")), build_region_file(payloads))?;
            files += 1;
        }
    }
    let _ = BlockPos::new(0, 0, 0);
    Ok(files)
}

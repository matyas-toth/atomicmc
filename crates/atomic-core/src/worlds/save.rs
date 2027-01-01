//! What a World has besides its terrain, in its own folder. Nothing in the files has the name of the World, so a folder
//! can be copied and renamed.

use crate::mob::fight::Fight;
use crate::reload::Away;
use crate::survival_persist::{SavedBlockEntity, serialize_block_entities};
use crate::tenant::TenantInner;
use crate::vanilla::block_entities::BlockEntitySnapshot;
use crate::vanilla::nbt::{Compound, Tag, to_snbt};
use crate::vanilla::selector::{EntityKind, EntityView};
use crate::vanilla::server_state::Border;
use crate::vanilla::weather::Weather;
use crate::worlds::Realm;
use atomic_protocol::types::BlockPos;
use atomic_world::bulk::{decode_sections, encode_sections};
use atomic_world::overlay::Patch;
use atomic_world::running::Running;
use atomic_world::{ChunkPos, Dimension, DimensionKind, World};
use flate2::Compression;
use flate2::read::DeflateDecoder;
use flate2::write::DeflateEncoder;
use rustc_hash::FxHashMap;
use serde::{Deserialize, Serialize};
use std::io::{Error, ErrorKind, Read, Result, Write};
use std::path::{Path, PathBuf};

pub const STATE: &str = "world.json";
pub const BLOCKS: &str = "blocks.dat";
/// The end of it is the version of the block states.
const MAGIC: &[u8; 16] = b"ATOMICBLK1.21.8\n";

/// Biomes painted by commands: kind of the dimension, chunk, section, one name or 64.
pub type Painted = Vec<(u8, i32, i32, u8, Vec<String>)>;
/// Changed blocks by the kind of their dimension.
pub type Blocks = [Changes; 3];

/// The changed blocks of a dimension: single ones, and those of sections with many.
#[derive(Default)]
pub struct Changes {
    pub blocks: Vec<(BlockPos, u16)>,
    pub sections: Vec<(ChunkPos, u8, Patch)>,
}

impl Changes {
    pub fn of(w: Option<&atomic_world::overlay::TenantWorld>) -> Self {
        let (blocks, sections) = w.map(|w| w.all_changes()).unwrap_or_default();
        Self { blocks, sections }
    }

    pub fn is_empty(&self) -> bool {
        self.blocks.is_empty() && self.sections.is_empty()
    }

    /// The chunks that have some.
    pub fn chunks(&self) -> impl Iterator<Item = ChunkPos> + '_ {
        self.blocks.iter().map(|(p, _)| ChunkPos::from_block(p.x, p.z)).chain(self.sections.iter().map(|s| s.0))
    }

    pub fn load(self, w: &mut atomic_world::overlay::TenantWorld) {
        w.load_deltas(&self.blocks);
        w.load_sections(self.sections);
    }
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct WorldSave {
    pub day_time: i64,
    pub weather: Weather,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub border: Option<Border>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fight: Option<Box<Fight>>,
    pub block_entities: Vec<SavedBlockEntity>,
    pub block_entity_extra: Vec<(u8, i32, i32, i32, String)>,
    /// Vanilla SNBT with `Dimension`, which is always the name of the first World's.
    pub entities: Vec<String>,
    /// Chunks that got their first mobs and block entities: 32x32 bit maps.
    pub populated: Vec<(u8, i32, i32, Vec<u32>)>,
    /// The terrain is not generated any more; this is what there was when that ended.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub land: Option<Vec<crate::features::Row>>,
    /// Somebody chose the time while the sun stands still.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub time_chosen: bool,
    pub painted: Painted,
    /// Redstone, liquids and pistons that were not finished, by the kind of their dimension.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub running: Vec<(u8, Running)>,
}

/// What a World hands over to be saved.
pub struct WorldSnapshot {
    pub world: World,
    pub folder: PathBuf,
    pub entities: Vec<Compound>,
    /// All of its changed blocks, if there are new ones.
    pub blocks: Option<Blocks>,
    pub rest: WorldSave,
}

/// After so many saves that left it out, a World is copied even if nothing seems to have changed: 5 minutes, which is
/// how often vanilla saves.
const REST: u32 = 30;

impl TenantInner {
    /// What goes on in a World and has to go on after it was saved.
    pub(crate) fn running(&self, world: World) -> Vec<(u8, Running)> {
        let now = self.meta.world_age.max(0) as u64;
        let of = |dim: Dimension| {
            let mut r = self.world_for(dim)?.running(now);
            self.block_entities.save_running(dim, &mut r);
            (!r.is_empty()).then_some((dim.kind as u8, r))
        };
        world.dimensions().into_iter().filter_map(of).collect()
    }

    pub(crate) fn resume(&mut self, world: World, saved: Vec<(u8, Running)>) {
        for (kind, r) in saved {
            self.world_for_mut(there(world, kind)).resume(r);
        }
    }

    /// Whether anything goes on that would stop without a save.
    pub(crate) fn is_running(&self) -> bool {
        self.worlds.all().any(|w| w.is_running()) || self.block_entities.is_running()
    }

    /// Something was changed that [`Self::looks`] does not see, and has to be saved.
    pub(crate) fn touch(&mut self, world: World) {
        self.survival_dirty = true;
        self.maybe_touched(world);
    }

    /// Something may have been changed in a World.
    pub(crate) fn maybe_touched(&mut self, world: World) {
        if let Some(r) = self.worlds.realm_mut(world) {
            r.touched = true;
        }
    }

    /// Everything of a World except its terrain, entities and block entities.
    fn world_rest(&self, r: &Realm) -> WorldSave {
        let mut populated = self.populated.save(r.world);
        // The order in memory changes from time to time without a reason.
        populated.sort_unstable();
        WorldSave {
            day_time: r.day_time,
            weather: r.weather,
            border: r.border,
            fight: r.fight.clone(),
            populated,
            land: r.settled.as_ref().map(crate::features::Settled::rows),
            time_chosen: r.time_chosen,
            painted: crate::vanilla::cmd_more::keep_painted(r.dims.iter().flatten().map(|w| &**w)),
            running: self.running(r.world),
            ..Default::default()
        }
    }

    /// A sum over what is in every World beside the first, in their order: which entities are where, how many block
    /// entities there are, and the rest as it is saved.
    fn looks(&self, views: &[EntityView]) -> Vec<u64> {
        let mut sums: FxHashMap<World, u64> = FxHashMap::default();
        let mut add = |world: World, what: &[u8]| {
            let sum = sums.entry(world).or_default();
            *sum = sum.wrapping_add(xxhash_rust::xxh3::xxh3_64(what));
        };
        let bytes = |parts: [u64; 5]| parts.map(u64::to_le_bytes).concat();
        for e in views.iter().filter(|e| !e.dim.world.is_first() && e.kind != EntityKind::Player) {
            let (x, y, z) = e.pos;
            add(e.dim.world, &bytes([e.eid as u64, x.to_bits(), y.to_bits(), z.to_bits(), (e.dim.kind as u64) << 1 | e.alive as u64]));
        }
        let kept = self.block_entities.keys().chain(self.block_entity_extra.keys());
        kept.filter(|k| !k.0.world.is_first()).for_each(|k| add(k.0.world, &bytes([k.0.kind as u64, k.1.x as u64, k.1.y as u64, k.1.z as u64, 0])));
        for r in &self.worlds.more {
            let mut rest = self.world_rest(r);
            // What waits in land that is not loaded only gets more and more late.
            for (_, running) in &mut rest.running {
                running.blocks.iter_mut().chain(&mut running.fluids).for_each(|t| t.4 = 0);
            }
            add(r.world, &serde_json::to_vec(&rest).unwrap_or_default());
        }
        self.worlds.more.iter().map(|r| sums.get(&r.world).copied().unwrap_or_default()).collect()
    }

    /// Worlds that are saved already as they are. Copying them again takes long when there are many mobs, and all of
    /// that happens within a tick. What was changed there without a trace waits for [`REST`], or for the next save
    /// that is not one of the regular ones: when a player leaves, the World closes or the server stops.
    pub(crate) fn resting_worlds(&mut self, views: &[EntityView], regular: bool) -> Vec<World> {
        for world in std::mem::take(self.selected.get_mut()) {
            self.maybe_touched(world);
        }
        let looks = self.looks(views);
        let mut resting = Vec::new();
        let mut late = false;
        for (r, look) in self.worlds.more.iter_mut().zip(looks) {
            let same = regular && !r.touched && r.copied == Some(look) && r.saved == r.mutations();
            // One at a time, so that they do not add up.
            if same && (r.left_out < REST || std::mem::replace(&mut late, true)) {
                r.left_out += 1;
                resting.push(r.world);
            } else {
                (r.copied, r.touched, r.left_out) = (Some(look), false, 0);
            }
        }
        resting
    }

    /// Copy what has to be saved of the Worlds beside the first, without the `resting` ones. `entities` are those of the
    /// whole Instance; the ones of these Worlds are taken out.
    pub(crate) fn world_snapshots(&mut self, folder: &Path, entities: &mut Vec<(Dimension, Compound)>, resting: &[World]) -> Vec<WorldSnapshot> {
        if self.worlds.more.is_empty() {
            return Vec::new();
        }
        let mut out = Vec::with_capacity(self.worlds.more.len());
        for i in 0..self.worlds.more.len() {
            let r = &self.worlds.more[i];
            let (world, mutations) = (r.world, r.mutations());
            if resting.contains(&world) {
                continue;
            }
            let new = mutations != r.saved;
            let blocks = new.then(|| std::array::from_fn(|k| Changes::of(r.dims[k].as_deref())));
            let own;
            (own, *entities) = std::mem::take(entities).into_iter().partition(|(d, _)| d.world == world);
            let rest = self.world_rest(r);
            out.push(WorldSnapshot { world, folder: folder.join(world.name()), entities: own.into_iter().map(|e| e.1).collect(), blocks, rest });
            self.worlds.more[i].saved = mutations;
        }
        out
    }
}

impl WorldSnapshot {
    /// Write the files, if the World still has its folder. `known` is what is in them already. If the whole Instance was
    /// moved, they go into the folder for that in `elsewhere`.
    pub(crate) fn write(
        self,
        block_entities: &BlockEntitySnapshot,
        extra: &[((Dimension, BlockPos), String)],
        known: &mut u64,
        elsewhere: Option<(&Away, &Path)>,
    ) -> Result<()> {
        let is_there = self.folder.join(super::config::FILE).is_file();
        if !is_there && !elsewhere.is_some_and(|(away, _)| away.is_gone()) {
            return Ok(());
        }
        let blocks = self.blocks.as_ref().map(pack).transpose()?;
        let mut save = self.rest;
        save.block_entities = serialize_block_entities(block_entities, self.world);
        save.entities = self.entities.into_iter().map(|c| to_snbt(&Tag::Compound(c))).collect();
        let own = extra.iter().filter(|((d, _), _)| d.world == self.world);
        save.block_entity_extra = own.map(|((d, p), s)| (d.kind as u8, p.x, p.y, p.z, s.clone())).collect();
        save.block_entity_extra.sort_unstable();
        let bytes = serde_json::to_vec(&save)?;
        let sum = xxhash_rust::xxh3::xxh3_64(&bytes);
        let put = |folder: &Path, known: &mut u64| -> Result<()> {
            if let Some(blocks) = &blocks {
                replace(&folder.join(BLOCKS), blocks)?;
            }
            if *known != sum {
                replace(&folder.join(STATE), &bytes)?;
                *known = sum;
            }
            Ok(())
        };
        let done = if is_there { put(&self.folder, known) } else { Ok(()) };
        match elsewhere {
            // It may have been moved in this moment.
            Some((away, folder)) if (!is_there || done.is_err()) && away.is_gone() => {
                let folder = folder.join(self.world.name());
                std::fs::create_dir_all(&folder)?;
                put(&folder, &mut 0)
            }
            _ => done,
        }
    }
}

/// Never leave half a file behind.
fn replace(path: &Path, bytes: &[u8]) -> Result<()> {
    let temp = path.with_extension("tmp");
    std::fs::write(&temp, bytes)?;
    std::fs::rename(&temp, path).or_else(|_| {
        // Windows refuses while another program looks at the file.
        std::fs::write(path, bytes)?;
        std::fs::remove_file(&temp)
    })
}

fn pack(blocks: &Blocks) -> Result<Vec<u8>> {
    let mut z = DeflateEncoder::new(MAGIC.to_vec(), Compression::fast());
    for Changes { blocks: list, .. } in blocks {
        z.write_all(&(list.len() as u32).to_le_bytes())?;
        let mut sorted: Vec<&(BlockPos, u16)> = list.iter().collect();
        // Next to each other they compress well.
        sorted.sort_unstable_by_key(|(p, _)| (p.x >> 4, p.z >> 4, p.y, p.z, p.x));
        let mut raw = Vec::with_capacity(list.len() * 12);
        for (p, st) in sorted {
            raw.extend_from_slice(&p.x.to_le_bytes());
            raw.extend_from_slice(&(p.y as i16).to_le_bytes());
            raw.extend_from_slice(&p.z.to_le_bytes());
            raw.extend_from_slice(&st.to_le_bytes());
        }
        z.write_all(&raw)?;
    }
    for l in blocks {
        let raw = encode_sections(&l.sections);
        z.write_all(&(raw.len() as u64).to_le_bytes())?;
        z.write_all(&raw)?;
    }
    z.finish()
}

fn unpack(bytes: &[u8]) -> Result<Blocks> {
    let broken = || Error::new(ErrorKind::InvalidData, "it is broken, or from another version");
    let body = bytes.strip_prefix(MAGIC).ok_or_else(broken)?;
    let mut raw = Vec::new();
    DeflateDecoder::new(body).read_to_end(&mut raw)?;
    let mut rest = raw.as_slice();
    let mut out = Blocks::default();
    for Changes { blocks: list, .. } in &mut out {
        let (count, more) = rest.split_first_chunk::<4>().ok_or_else(broken)?;
        let count = u32::from_le_bytes(*count) as usize;
        let (entries, more) = more.split_at_checked(count.checked_mul(12).ok_or_else(broken)?).ok_or_else(broken)?;
        rest = more;
        list.reserve(count);
        for e in entries.chunks_exact(12) {
            let int = |i: usize| i32::from_le_bytes([e[i], e[i + 1], e[i + 2], e[i + 3]]);
            let short = |i: usize| u16::from_le_bytes([e[i], e[i + 1]]);
            list.push((BlockPos::new(int(0), i32::from(short(4) as i16), int(6)), short(10)));
        }
    }
    // Files from before there were sections end here.
    for l in out.iter_mut().filter(|_| !rest.is_empty()) {
        let (len, more) = rest.split_first_chunk::<8>().ok_or_else(broken)?;
        let (raw, more) = more.split_at_checked(u64::from_le_bytes(*len) as usize).ok_or_else(broken)?;
        l.sections = decode_sections(raw).ok_or_else(broken)?;
        rest = more;
    }
    Ok(out)
}

/// Read what [`WorldSnapshot::write`] wrote. A World nobody was in yet has nothing.
pub fn read(folder: &Path) -> std::result::Result<(Option<WorldSave>, Blocks), String> {
    let open = |name: &str| match std::fs::read(folder.join(name)) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("{}: {e}", folder.join(name).display())),
    };
    let bad = |name: &str, e: String| format!("{}: {e}", folder.join(name).display());
    let state = open(STATE)?.map(|b| serde_json::from_slice(&b)).transpose().map_err(|e| bad(STATE, e.to_string()))?;
    let blocks = open(BLOCKS)?.map(|b| unpack(&b)).transpose().map_err(|e| bad(BLOCKS, e.to_string()))?;
    Ok((state, blocks.unwrap_or_default()))
}

/// The same place in a World of any name.
pub fn there(world: World, kind: u8) -> Dimension {
    world.dimension(DimensionKind::from_u8(kind))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_come_back() {
        let of = |blocks| Changes { blocks, sections: Vec::new() };
        let mut blocks: Blocks = [
            (0..5000).map(|i| (BlockPos::new(i - 2500, i % 384 - 64, -i * 7), (i % 9000) as u16)).collect(),
            Vec::new(),
            vec![(BlockPos::new(-29_999_999, 255, 29_999_999), 27_000)],
        ]
        .map(of);
        let data = std::sync::Arc::new(atomic_world::section::ChunkSection::new_uniform(9, 0));
        blocks[1].sections.push((ChunkPos::new(-3, 7), 5, Patch { data, changed: None }));
        let packed = pack(&blocks).unwrap();
        let back = unpack(&packed).unwrap();
        for (a, b) in blocks.iter().zip(&back) {
            let sorted = |l: &Changes| {
                let mut l: Vec<_> = l.blocks.iter().map(|(p, s)| (p.x, p.y, p.z, *s)).collect();
                l.sort_unstable();
                l
            };
            assert_eq!(sorted(a), sorted(b));
            assert_eq!(encode_sections(&a.sections), encode_sections(&b.sections));
        }
        assert!(unpack(&packed[..packed.len() - 9]).is_err() && unpack(b"something else entirely").is_err());
    }
}

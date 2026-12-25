//! Points of interest: beds, workstations, bells and whatever else mobs look for
//! (`PoiManager`, `PoiTypes`).
//!
//! A chunk is only indexed once somebody asks about it, so worlds without villagers never pay
//! for this. How many villagers hold a point is not saved: whoever indexes a chunk counts them.

use crate::overlay::TenantWorld;
use crate::ChunkPos;
use atomic_protocol::types::BlockPos;
use rustc_hash::FxHashMap;
use std::sync::LazyLock;

pub const HOME: u8 = 13;
pub const MEETING: u8 = 14;
pub const BEEHIVE: u8 = 15;
pub const BEE_NEST: u8 = 16;
pub const NETHER_PORTAL: u8 = 17;
pub const LODESTONE: u8 = 18;
pub const LIGHTNING_ROD: u8 = 19;

/// Workstations in the order of `PoiTypes`; the index is the type.
const STATIONS: [&str; 13] = [
    "blast_furnace",
    "smoker",
    "cartography_table",
    "brewing_stand",
    "composter",
    "barrel",
    "fletching_table",
    "cauldron",
    "lectern",
    "stonecutter",
    "loom",
    "smithing_table",
    "grindstone",
];

/// Type of point by block state, 255 for none.
static TYPES: LazyLock<Box<[u8]>> = LazyLock::new(|| {
    (0..atomic_data::state_count() as u16)
        .map(|s| {
            let name = atomic_data::block_def_for_state(s).name;
            if let Some(i) = STATIONS.iter().position(|n| *n == name) {
                return i as u8;
            }
            match name {
                "water_cauldron" | "lava_cauldron" | "powder_snow_cauldron" => 7,
                "bell" => MEETING,
                "beehive" => BEEHIVE,
                "bee_nest" => BEE_NEST,
                "nether_portal" => NETHER_PORTAL,
                "lodestone" => LODESTONE,
                "lightning_rod" => LIGHTNING_ROD,
                n if n.ends_with("_bed") && crate::vredstone::prop(s, "part") == Some("head") => HOME,
                _ => 255,
            }
        })
        .collect()
});

/// `PoiTypes.forState`
pub fn type_of(state: u16) -> Option<u8> {
    TYPES.get(state as usize).copied().filter(|t| *t != 255)
}

/// `PoiType.maxTickets`
pub fn tickets(kind: u8) -> u8 {
    match kind {
        MEETING => 32,
        k if k <= HOME => 1,
        _ => 0,
    }
}

/// `PoiType.validRange`
pub fn valid_range(kind: u8) -> i32 {
    if kind == MEETING {
        6
    } else {
        1
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Poi {
    pub pos: BlockPos,
    pub kind: u8,
    /// Villagers that hold it.
    pub used: u8,
}

/// `PoiManager.Occupancy`
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Occupancy {
    HasSpace,
    Any,
}

impl Poi {
    fn fits(&self, o: Occupancy) -> bool {
        o == Occupancy::Any || self.used < tickets(self.kind)
    }
}

pub type Index = FxHashMap<ChunkPos, Vec<Poi>>;

fn dist2(a: BlockPos, b: BlockPos) -> i64 {
    let d = |x: i32, y: i32| ((x - y) as i64).pow(2);
    d(a.x, b.x) + d(a.y, b.y) + d(a.z, b.z)
}

fn chunks_around(at: BlockPos, radius: i32) -> impl Iterator<Item = ChunkPos> {
    let (a, b) = (ChunkPos::from_block(at.x - radius, at.z - radius), ChunkPos::from_block(at.x + radius, at.z + radius));
    (a.x..=b.x).flat_map(move |x| (a.z..=b.z).map(move |z| ChunkPos { x, z }))
}

impl TenantWorld {
    /// Index chunks around a block; those that were not known yet are returned, so that whoever
    /// holds something there can be counted.
    pub fn index_pois(&mut self, at: BlockPos, radius: i32) -> Vec<ChunkPos> {
        let mut new = Vec::new();
        for c in chunks_around(at, radius) {
            if !self.pois.contains_key(&c) && self.is_ready(c) {
                let l = self.scan_pois(c);
                self.pois.insert(c, l);
                new.push(c);
            }
        }
        new
    }

    fn scan_pois(&self, c: ChunkPos) -> Vec<Poi> {
        let min = self.dimension.min_y();
        let mut out = Vec::new();
        for (i, s) in self.sections(c).iter().enumerate() {
            if !s.any_state(|st| type_of(st).is_some()) {
                continue;
            }
            for k in 0..4096usize {
                let (x, y, z) = (k & 15, k >> 8, k >> 4 & 15);
                if let Some(kind) = type_of(s.get(x, y, z)) {
                    let pos = BlockPos::new(c.x * 16 + x as i32, min + (i * 16 + y) as i32, c.z * 16 + z as i32);
                    out.push(Poi { pos, kind, used: 0 });
                }
            }
        }
        out
    }

    /// `ServerLevel.updatePOIOnBlockStateChange`
    pub(crate) fn poi_changed(&mut self, pos: BlockPos, old: u16, new: u16) {
        if self.pois.is_empty() {
            return;
        }
        let (a, b) = (type_of(old), type_of(new));
        if a == b {
            return;
        }
        let Some(l) = self.pois.get_mut(&ChunkPos::from_block(pos.x, pos.z)) else { return };
        l.retain(|p| p.pos != pos);
        if let Some(kind) = b {
            l.push(Poi { pos, kind, used: 0 });
        }
    }

    pub fn poi(&self, p: BlockPos) -> Option<Poi> {
        self.pois.get(&ChunkPos::from_block(p.x, p.z))?.iter().find(|q| q.pos == p).copied()
    }

    fn poi_mut(&mut self, p: BlockPos) -> Option<&mut Poi> {
        self.pois.get_mut(&ChunkPos::from_block(p.x, p.z))?.iter_mut().find(|q| q.pos == p)
    }

    /// `PoiRecord.acquireTicket`
    pub fn take_poi(&mut self, p: BlockPos) -> bool {
        match self.poi_mut(p) {
            Some(q) if q.used < tickets(q.kind) => {
                q.used += 1;
                true
            }
            _ => false,
        }
    }

    /// `PoiManager.release`
    pub fn release_poi(&mut self, p: BlockPos) {
        if let Some(q) = self.poi_mut(p) {
            q.used = q.used.saturating_sub(1);
        }
    }

    /// `PoiManager.getInRange`, nearest first. Only looks at chunks that have been indexed.
    pub fn pois_near(&self, at: BlockPos, radius: i32, occupancy: Occupancy, kind: impl Fn(u8) -> bool) -> Vec<Poi> {
        let max = (radius as i64).pow(2);
        let mut out: Vec<Poi> = chunks_around(at, radius)
            .filter_map(|c| self.pois.get(&c))
            .flatten()
            .filter(|p| kind(p.kind) && p.fits(occupancy) && dist2(p.pos, at) <= max)
            .copied()
            .collect();
        out.sort_by_key(|p| dist2(p.pos, at));
        out
    }

    /// `PoiManager.sectionsToVillage`: how far the next section with a held bed, bell or
    /// workstation is, 7 when there is none.
    pub fn sections_to_village(&self, at: BlockPos) -> i32 {
        let (cx, cy, cz) = (at.x >> 4, at.y >> 4, at.z >> 4);
        let mut best = 7i32;
        for r in 0..=6i32 {
            if r >= best {
                break;
            }
            for x in -r..=r {
                for z in -r..=r {
                    if x.abs() != r && z.abs() != r {
                        continue;
                    }
                    let Some(l) = self.pois.get(&ChunkPos { x: cx + x, z: cz + z }) else { continue };
                    for p in l.iter().filter(|p| p.used > 0) {
                        best = best.min(r.max(((p.pos.y >> 4) - cy).abs()));
                    }
                }
            }
        }
        best
    }

    /// `BehaviorUtils.findSectionClosestToVillage`: middle of a section that is nearer to a
    /// village than this one.
    pub fn closest_village_section(&self, at: BlockPos, radius: i32) -> Option<BlockPos> {
        let (cx, cy, cz) = (at.x >> 4, at.y >> 4, at.z >> 4);
        let mut held: Vec<[i32; 3]> = Vec::new();
        for x in -radius - 6..=radius + 6 {
            for z in -radius - 6..=radius + 6 {
                let Some(l) = self.pois.get(&ChunkPos { x: cx + x, z: cz + z }) else { continue };
                for p in l.iter().filter(|p| p.used > 0) {
                    let s = [cx + x, p.pos.y >> 4, cz + z];
                    if !held.contains(&s) {
                        held.push(s);
                    }
                }
            }
        }
        let far = |x: i32, y: i32, z: i32| {
            let d = |s: &[i32; 3]| (s[0] - x).abs().max((s[1] - y).abs()).max((s[2] - z).abs());
            held.iter().map(d).min().unwrap_or(7).min(7)
        };
        let mut best = (far(cx, cy, cz), None);
        for z in cz - radius..=cz + radius {
            for y in cy - radius..=cy + radius {
                for x in cx - radius..=cx + radius {
                    let n = far(x, y, z);
                    if n < best.0 {
                        best = (n, Some(BlockPos::new(x * 16 + 8, y * 16 + 8, z * 16 + 8)));
                    }
                }
            }
        }
        best.1
    }

    /// `ServerLevel.isVillage`
    pub fn is_village(&self, at: BlockPos) -> bool {
        self.sections_to_village(at) <= 1
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::section::SectionInterner;

    fn state(n: &str) -> u16 {
        atomic_data::default_state_by_name(n).unwrap()
    }

    #[test]
    fn points_follow_the_blocks() {
        let i = SectionInterner::new();
        let mut w = TenantWorld::flat(1);
        w.base(ChunkPos { x: 0, z: 0 });
        let (bell, lectern) = (BlockPos::new(3, 80, 4), BlockPos::new(5, 80, 5));
        w.set_block_raw(bell, state("bell"), &i);
        assert_eq!(w.index_pois(bell, 2), vec![ChunkPos { x: 0, z: 0 }]);
        assert!(w.index_pois(bell, 2).is_empty());
        w.set_block_raw(lectern, state("lectern"), &i);
        let l = w.pois_near(bell, 48, Occupancy::HasSpace, |_| true);
        assert_eq!(l.iter().map(|p| p.kind).collect::<Vec<_>>(), [MEETING, 8]);
        assert_eq!(w.sections_to_village(bell), 7);
        assert!(w.take_poi(lectern) && !w.take_poi(lectern));
        assert_eq!(w.pois_near(bell, 48, Occupancy::HasSpace, |_| true).len(), 1);
        assert_eq!(w.sections_to_village(BlockPos::new(40, 90, 4)), 2);
        assert!(w.is_village(bell));
        w.set_block_raw(lectern, 0, &i);
        assert_eq!(w.poi(lectern), None);
        assert!(!w.is_village(bell));
    }

    #[test]
    fn only_the_head_of_a_bed_counts() {
        let n = (0..atomic_data::state_count() as u16).filter(|s| type_of(*s) == Some(HOME)).count();
        assert_eq!(n, 16 * 8);
    }
}

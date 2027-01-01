//! Who is where while the mobs of a tick take their turns, so that nobody has to look at everybody.

use super::{dims, index_of, WorldMob};
use crate::tenant::TenantInner;
use atomic_world::physics::Aabb;
use atomic_world::Dimension;
use rustc_hash::FxHashMap;

/// Side of a cell in blocks.
const CELL: f64 = 4.0;
/// How far somebody may have come since they were put into a cell, and how much they may have grown.
const SLACK: f64 = 1.0;

type Cell = (Dimension, i32, i32);

/// Mobs by columns of the world. Whoever had their turn is put where they are now, see [`moved`].
/// The others can only have been pushed, which moves them in their own turn, unless something puts
/// them elsewhere at once: that has to call [`moved`] as well.
pub struct Near {
    cells: FxHashMap<Cell, Vec<i32>>,
    at: FxHashMap<i32, Cell>,
    /// Dimensions with players. Mobs of the others are not in `cells`: hardly anything happens there, and there can
    /// be many of them.
    dims: Vec<Dimension>,
    /// Mobs with higher ids came during this tick, and are looked at one by one.
    last: i32,
    /// Half of the width of the widest mob in `cells`.
    reach: f64,
    /// Which kinds there are.
    kinds: Vec<u16>,
    /// The same by id, which is faster to ask with many mobs.
    known: [bool; 256],
    /// Dimension and position of every player when the tick began.
    players: Vec<(Dimension, f64, f64)>,
}

fn cell(v: f64) -> i32 {
    (v / CELL).floor() as i32
}

impl Near {
    pub fn new(g: &TenantInner) -> Self {
        let players: Vec<_> = g.players.values().map(|p| (p.dimension, p.x, p.z)).collect();
        let mut dims = Vec::new();
        for (dim, ..) in &players {
            if !dims.contains(dim) {
                dims.push(*dim);
            }
        }
        let last = g.mobs.last().map_or(0, |m| m.entity_id);
        let mut near = Near { cells: FxHashMap::default(), at: FxHashMap::default(), dims, last, reach: 0.0, kinds: Vec::new(), known: [false; 256], players };
        g.mobs.iter().for_each(|m| near.put(m));
        near
    }

    /// Note where a mob is.
    fn put(&mut self, m: &WorldMob) {
        if m.entity_id > self.last {
            return;
        }
        match self.known.get_mut(m.entity_type_id as usize) {
            Some(true) => {}
            Some(known) => {
                *known = true;
                self.kinds.push(m.entity_type_id);
            }
            None if self.kinds.contains(&m.entity_type_id) => {}
            None => self.kinds.push(m.entity_type_id),
        }
        // Their size is only asked after this, which takes longer than all else.
        if !self.dims.contains(&m.dimension) && !self.at.contains_key(&m.entity_id) {
            return;
        }
        self.reach = self.reach.max(dims(m).0 / 2.0);
        let (id, to) = (m.entity_id, (m.dimension, cell(m.x), cell(m.z)));
        let from = self.at.insert(id, to);
        if from == Some(to) {
            return;
        }
        if let Some(l) = from.and_then(|c| self.cells.get_mut(&c)) {
            l.retain(|x| *x != id);
        }
        self.cells.entry(to).or_default().push(id);
    }

    /// Places in `g.mobs`, in order, of all that may touch `b`.
    fn touching(&self, g: &TenantInner, dim: Dimension, b: &Aabb, small: bool) -> Vec<usize> {
        let by = self.reach + SLACK;
        let (xs, zs) = (cell(b.min[0] - by)..=cell(b.max[0] + by), cell(b.min[2] - by)..=cell(b.max[2] + by));
        let mut ids = Vec::new();
        if small {
            for x in xs {
                for z in zs.clone() {
                    ids.extend(self.cells.get(&(dim, x, z)).into_iter().flatten());
                }
            }
        } else {
            ids.extend(self.at.iter().filter(|(_, c)| c.0 == dim && xs.contains(&c.1) && zs.contains(&c.2)).map(|(id, _)| *id));
        }
        ids.sort_unstable();
        let mut places: Vec<usize> = ids.into_iter().filter_map(|id| index_of(g, id)).collect();
        places.extend(g.mobs.partition_point(|m| m.entity_id <= self.last)..g.mobs.len());
        places
    }
}

/// Places in `g.mobs`, in order, of all that may touch `b`. All of them outside of
/// [`crate::tenant::TenantRuntime::tick_mobs`], and for boxes that cover much of the world, unless most mobs are in
/// dimensions nobody is in.
pub fn touching(g: &TenantInner, dim: Dimension, b: &Aabb) -> Vec<usize> {
    let small = (b.max[0] - b.min[0]) * (b.max[2] - b.min[2]) <= 24.0 * 24.0;
    match &g.near {
        Some(near) if (small || near.at.len() * 4 < g.mobs.len()) && near.dims.contains(&dim) => near.touching(g, dim, b, small),
        _ => (0..g.mobs.len()).collect(),
    }
}

/// Every kind of mob there is, if that is known.
pub fn kinds(g: &TenantInner) -> Option<&[u16]> {
    let near = g.near.as_ref()?;
    // Not after somebody new came.
    (g.mobs.last().is_none_or(|m| m.entity_id <= near.last)).then_some(&near.kinds)
}

/// After the turn of a mob, and of those it carries, or after it was put somewhere else.
pub fn moved(g: &mut TenantInner, id: i32) {
    let Some(mut near) = g.near.take() else { return };
    let mut open = vec![id];
    while let Some(id) = open.pop() {
        if let Some(i) = index_of(g, id) {
            near.put(&g.mobs[i]);
        }
        open.extend(g.riding.passengers(id));
    }
    g.near = Some(near);
}

/// Whether a player is within `r` blocks in both horizontal directions.
pub fn player_within(g: &TenantInner, m: &WorldMob, r: f64) -> bool {
    let close = |dim: Dimension, x: f64, z: f64| dim == m.dimension && (x - m.x).abs() <= r && (z - m.z).abs() <= r;
    match &g.near {
        Some(near) => near.players.iter().any(|p| close(p.0, p.1, p.2)),
        None => g.players.values().any(|p| close(p.dimension, p.x, p.z)),
    }
}

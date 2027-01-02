//! Where players come in: the spawn of the Instance, and where somebody was last.

use super::config::Spot;
use crate::tenant::{TenantInner, TenantRuntime};
use crate::vanilla::respawn::dangerous;
use atomic_protocol::types::BlockPos;
use atomic_world::overlay::TenantWorld;
use atomic_world::physics::{Aabb, block_collisions};
use atomic_world::vredstone::{Dir, face_sturdy};
use atomic_world::{Dimension, DimensionKind, World, blocks};
use uuid::Uuid;

/// The spawn of an Instance (`/setspawn`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpawnPlace {
    pub dim: Dimension,
    pub at: Spot,
}

impl std::fmt::Display for SpawnPlace {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} in {}", self.at, describe(self.dim))
    }
}

/// `farms`, or `the_nether of farms`
pub fn describe(dim: Dimension) -> String {
    match dim.kind {
        DimensionKind::Overworld => dim.world.name().into(),
        DimensionKind::TheNether => format!("the Nether of {}", dim.world.name()),
        DimensionKind::TheEnd => format!("the End of {}", dim.world.name()),
    }
}

/// Where somebody comes in who joins.
pub struct Landing {
    pub dim: Dimension,
    /// Somewhere around the spawn of the World otherwise.
    pub at: Option<Spot>,
}

impl TenantInner {
    /// The spawn of the Instance, if there is one and its World is open.
    pub fn instance_spawn(&self) -> Option<SpawnPlace> {
        self.settings.spawn.filter(|s| self.worlds.has(s.dim.world))
    }

    pub(crate) fn landing(&self, uuid: Uuid) -> Landing {
        let saved = self.offline_players.get(&uuid);
        let dim = self.offline_survival.get(&uuid).map_or(Dimension::OVERWORLD, |s| s.dimension);
        let always = self.home.as_ref().is_some_and(|home| home.instance().always_spawn_on_join);
        let stays = saved.is_some() && self.worlds.has(dim.world);
        match (self.instance_spawn(), saved) {
            (Some(s), _) if always || !stays => Landing { dim: s.dim, at: Some(s.at) },
            (_, Some(p)) if stays => Landing { dim, at: Some(Spot { x: p.x, y: p.y, z: p.z, yaw: p.yaw, pitch: p.pitch }) },
            _ => Landing { dim: Dimension::OVERWORLD, at: None },
        }
    }

    /// Where somebody comes in who goes to a World.
    pub fn arrival(&self, world: World) -> SpawnPlace {
        let dim = self.entry(world);
        let at = match self.worlds.realm(world) {
            Some(r) => r.config.spawn.unwrap_or_else(|| Spot::on(self.spawn_point(dim))),
            None => Spot { yaw: self.spawn_angle(dim), ..Spot::on(self.spawn_point(dim)) },
        };
        SpawnPlace { dim, at }
    }
}

impl TenantRuntime {
    /// Bring a player to a place in any World.
    pub(crate) fn send_to(&self, g: &mut TenantInner, eid: i32, to: SpawnPlace) {
        let Some(from) = g.players.get(&eid).map(|p| p.dimension) else { return };
        let interner = self.interner.clone();
        if g.players[&eid].vitals.is_dead {
            self.respawn_player(g, eid, &interner);
        }
        let from = g.players.get(&eid).map_or(from, |p| p.dimension);
        self.stop_riding(g, eid);
        self.wake_up(g, eid, true, true, &interner);
        let (pos, rot) = ([to.at.x, to.at.y, to.at.z], (to.at.yaw, to.at.pitch));
        if from != to.dim {
            self.change_dimension(g, eid, to.dim, pos, rot, 0);
        } else {
            let comp = self.compression();
            if let Some(p) = g.players.get_mut(&eid) {
                p.vitals.fall_distance = 0.0;
                p.is_gliding = false;
                crate::vanilla::player_move::send_teleport(p, pos, rot, 0, comp);
            }
            self.update_view(g, eid);
        }
        self.update_sleeping_players(g);
        g.survival_dirty = true;
    }
}

/// A place without the fall below it or the blocks in it: straight down to the ground or water, or up to where there is
/// room. If that would hurt or there is nothing below, somewhere safe nearby. The place itself if there is no such thing.
pub fn on_ground(w: &TenantWorld, at: Spot) -> Spot {
    landing(w, at).unwrap_or(at)
}

/// The same, or nothing if there is no such place.
pub fn landing(w: &TenantWorld, at: Spot) -> Option<Spot> {
    let (min, max) = (f64::from(w.dimension.min_y()), f64::from(w.dimension.max_y()) + 1.0);
    let block = |y: f64| Spot { y, ..at }.block();
    let blocked = |y: f64| !block_collisions(w, &Aabb::of_entity(at.x, y, at.z, 0.6, 1.8)).is_empty();
    let wet = |y: f64| atomic_data::state_bits::fluid_kind(w.get_block(block(y))) != 0;
    let mut y = at.y.clamp(min, max);
    while y < max && blocked(y) {
        y = y.floor() + 1.0;
    }
    while y > min && !wet(y) && !wet(y - 1.0) && !blocked(y - 1.0) {
        y -= 1.0;
    }
    let harms = |y: f64| dangerous(w.get_block(block(y)));
    if y > min && !harms(y) && !harms(y - 1.0) {
        return Some(Spot { y, ..at });
    }
    safe_place(w, at.block(), 8).map(|p| Spot { yaw: at.yaw, pitch: at.pitch, ..Spot::on(p) })
}

/// Somewhere to stand near a block: solid ground below that does no harm, and room for two blocks above it. The highest
/// such place of the nearest column, but below the roof of the Nether.
pub fn safe_place(w: &TenantWorld, near: BlockPos, radius: i32) -> Option<BlockPos> {
    let mut columns: Vec<(i32, i32)> = (-radius..=radius).flat_map(|x| (-radius..=radius).map(move |z| (x, z))).collect();
    columns.sort_by_key(|(x, z)| x * x + z * z);
    columns.into_iter().find_map(|(x, z)| safe_in_column(w, near.x + x, near.z + z))
}

pub fn safe_in_column(w: &TenantWorld, x: i32, z: i32) -> Option<BlockPos> {
    use atomic_world::worldgen::level::HeightmapKind;
    let top = if w.dimension.is_nether() { 120 } else { w.height(HeightmapKind::WorldSurface, x, z) };
    let at = |y: i32| w.get_block(BlockPos::new(x, y, z));
    (w.dimension.min_y() + 1..=top.min(w.dimension.max_y() - 1)).rev().map(|y| BlockPos::new(x, y, z)).find(|p| {
        let (floor, feet, head) = (at(p.y - 1), at(p.y), at(p.y + 1));
        stands_on(floor) && is_free(feet) && is_free(head)
    })
}

fn name(st: u16) -> &'static str {
    atomic_data::block_def_for_state(st).name
}

fn stands_on(st: u16) -> bool {
    face_sturdy(st, Dir::Up) && !matches!(name(st), "magma_block" | "cactus" | "campfire" | "soul_campfire")
}

fn is_free(st: u16) -> bool {
    blocks::is_air(st)
        || atomic_data::collision_boxes(st).is_empty()
            && atomic_data::state_bits::fluid_kind(st) == 0
            && !matches!(name(st), "fire" | "soul_fire" | "sweet_berry_bush" | "wither_rose" | "nether_portal" | "end_portal" | "powder_snow" | "cobweb")
}

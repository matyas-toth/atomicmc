//! The Worlds of an Instance.
//!
//! Every Instance has a first World with the three dimensions of vanilla, whose settings are those of the Instance. More
//! Worlds have a folder each, with a `world.toml` for what is different there and with their own saves. Players, their
//! inventories and the scoreboard belong to the Instance; time, weather and the border belong to a World.

pub mod commands;
pub mod config;
pub mod legacy;
pub mod load;
pub mod make;
pub mod places;
pub mod save;
pub mod schematic;
pub mod vanilla;

use crate::features::{Settled, terrain};
use crate::mob::fight::Fight;
use crate::mob::wanderers::Visits;
use crate::tenant::TenantInner;
use crate::vanilla::gamerules::GameRules;
use crate::vanilla::respawn::SleepStatus;
use crate::vanilla::server_state::Border;
use crate::vanilla::weather::Weather;
use atomic_protocol::types::BlockPos;
use atomic_world::overlay::TenantWorld;
use atomic_world::physics::Aabb;
use atomic_world::source::WorldSource;
use atomic_world::world_map::WorldMap;
use atomic_world::{Dimension, DimensionKind, World};
use config::{Overrides, WorldConfig};
use std::sync::Arc;

/// A World beside the first one.
pub struct Realm {
    pub world: World,
    pub config: WorldConfig,
    /// By kind; those nobody was in yet are not there.
    pub dims: [Option<Box<TenantWorld>>; 3],
    /// Terrain from files, by kind.
    pub maps: [Option<Arc<WorldMap>>; 3],
    /// Its terrain is not generated any more.
    pub(crate) settled: Option<Settled>,
    pub day_time: i64,
    /// Somebody chose the time while the sun stands still.
    pub time_chosen: bool,
    pub weather: Weather,
    pub raining: bool,
    pub thundering: bool,
    pub border: Option<Border>,
    pub fight: Option<Box<Fight>>,
    pub visits: Visits,
    pub sleep: SleepStatus,
    /// Mutations of its blocks when they were last saved.
    pub(crate) saved: u64,
    /// How it looked when it was last copied to be saved, see [`TenantInner::resting_worlds`].
    pub(crate) copied: Option<u64>,
    /// Somebody was there or something was changed there since.
    pub(crate) touched: bool,
    /// How many saves in a row left it out since.
    pub(crate) left_out: u32,
}

impl Realm {
    pub fn new(world: World, config: WorldConfig, maps: [Option<Arc<WorldMap>>; 3]) -> Self {
        Self {
            world,
            config,
            dims: Default::default(),
            maps,
            settled: None,
            day_time: 1000,
            time_chosen: false,
            weather: Weather::default(),
            raining: false,
            thundering: false,
            border: None,
            fight: None,
            visits: Visits::default(),
            sleep: SleepStatus::default(),
            saved: 0,
            copied: None,
            touched: false,
            left_out: 0,
        }
    }

    /// Where players come in.
    pub fn entry(&self) -> Dimension {
        self.world.dimension(self.config.entry)
    }

    /// The shared terrain of a dimension.
    pub fn source(&self, kind: DimensionKind) -> Arc<WorldSource> {
        match &self.dims[kind as usize] {
            Some(w) => w.source.clone(),
            None => terrain(kind, self.config.seed, self.config.level, self.maps[kind as usize].as_ref(), self.settled.as_ref()),
        }
    }

    /// Its folder is somewhere else now.
    pub(crate) fn moved(&self, folder: &std::path::Path) {
        for (map, file) in self.maps.iter().zip(load::MAPS) {
            map.iter().for_each(|m| m.moved(folder.join(file)));
        }
    }

    pub fn mutations(&self) -> u64 {
        self.dims.iter().flatten().map(|w| w.total_mutations).sum()
    }
}

/// The blocks of all Worlds of an Instance.
pub struct Worlds {
    pub first: TenantWorld,
    pub nether: Option<Box<TenantWorld>>,
    pub end: Option<Box<TenantWorld>>,
    /// The terrain of the first World is not generated any more.
    pub(crate) settled: Option<Settled>,
    /// By name.
    pub more: Vec<Realm>,
    /// Stands in for a World that is gone, so that whoever still has one of its positions finds nothing there.
    nowhere: Option<Box<TenantWorld>>,
}

impl Worlds {
    pub fn new(first: TenantWorld, settled: Option<Settled>) -> Self {
        Self { first, nether: None, end: None, settled, more: Vec::new(), nowhere: None }
    }

    pub fn realm(&self, world: World) -> Option<&Realm> {
        if world.is_first() { None } else { self.more.iter().find(|r| r.world == world) }
    }

    pub fn realm_mut(&mut self, world: World) -> Option<&mut Realm> {
        if world.is_first() { None } else { self.more.iter_mut().find(|r| r.world == world) }
    }

    pub fn has(&self, world: World) -> bool {
        world.is_first() || self.realm(world).is_some()
    }

    /// A dimension if somebody was there already.
    #[inline]
    pub fn get(&self, dim: Dimension) -> Option<&TenantWorld> {
        if !dim.world.is_first() {
            return self.realm(dim.world)?.dims[dim.kind as usize].as_deref();
        }
        match dim.kind {
            DimensionKind::Overworld => Some(&self.first),
            DimensionKind::TheNether => self.nether.as_deref(),
            DimensionKind::TheEnd => self.end.as_deref(),
        }
    }

    pub fn existing_mut(&mut self, dim: Dimension) -> Option<&mut TenantWorld> {
        if !dim.world.is_first() {
            return self.realm_mut(dim.world)?.dims[dim.kind as usize].as_deref_mut();
        }
        match dim.kind {
            DimensionKind::Overworld => Some(&mut self.first),
            DimensionKind::TheNether => self.nether.as_deref_mut(),
            DimensionKind::TheEnd => self.end.as_deref_mut(),
        }
    }

    /// A dimension, made ready if nobody was there yet.
    pub fn get_mut(&mut self, dim: Dimension) -> &mut TenantWorld {
        let Self { first, nether, end, settled, more, nowhere } = self;
        let loot = first.loot.clone();
        if dim.world.is_first() {
            let (seed, level) = (first.seed, first.source.level);
            let other = match dim.kind {
                DimensionKind::Overworld => return first,
                DimensionKind::TheNether => nether,
                DimensionKind::TheEnd => end,
            };
            return other.get_or_insert_with(|| Box::new(TenantWorld::at(dim, terrain(dim.kind, seed, level, None, settled.as_ref())).with_loot(loot)));
        }
        match more.iter_mut().find(|r| r.world == dim.world) {
            Some(realm) => {
                if realm.dims[dim.kind as usize].is_none() {
                    let source = realm.source(dim.kind);
                    realm.dims[dim.kind as usize] = Some(Box::new(TenantWorld::at(dim, source).with_loot(loot)));
                }
                realm.dims[dim.kind as usize].as_deref_mut().expect("just made")
            }
            None => {
                if nowhere.as_ref().is_none_or(|w| w.dimension != dim) {
                    *nowhere = Some(Box::new(TenantWorld::at(dim, WorldSource::solid(dim.kind))));
                }
                nowhere.as_deref_mut().expect("just made")
            }
        }
    }

    pub fn source(&self, dim: Dimension) -> Arc<WorldSource> {
        match (self.get(dim), self.realm(dim.world)) {
            (Some(w), _) => w.source.clone(),
            (None, Some(realm)) => realm.source(dim.kind),
            (None, None) => terrain(dim.kind, self.first.seed, self.first.source.level, None, self.settled.as_ref()),
        }
    }

    /// Every dimension somebody was in.
    pub fn all(&self) -> impl Iterator<Item = &TenantWorld> {
        let own = [Some(&self.first), self.nether.as_deref(), self.end.as_deref()];
        own.into_iter().flatten().chain(self.more.iter().flat_map(|r| r.dims.iter().flatten().map(|w| &**w)))
    }

    pub fn all_mut(&mut self) -> impl Iterator<Item = &mut TenantWorld> {
        let own = [Some(&mut self.first), self.nether.as_deref_mut(), self.end.as_deref_mut()];
        own.into_iter().flatten().chain(self.more.iter_mut().flat_map(|r| r.dims.iter_mut().flatten().map(|w| &mut **w)))
    }
}

/// The game rules of a World: its own ones, and those of the Instance for the rest.
#[derive(Clone, Copy)]
pub struct Rules<'a> {
    own: &'a [(usize, i32)],
    base: &'a GameRules,
}

impl Rules<'_> {
    #[inline]
    pub fn get_int(&self, idx: usize) -> i32 {
        self.own.iter().find(|r| r.0 == idx).map_or_else(|| self.base.get_int(idx), |r| r.1)
    }

    #[inline]
    pub fn get_bool(&self, idx: usize) -> bool {
        self.get_int(idx) != 0
    }

    pub fn display(&self, idx: usize) -> String {
        GameRules::shown(idx, self.get_int(idx))
    }
}

/// What is different from World to World. The first one has the settings of the Instance, and the others fall back to
/// them.
impl TenantInner {
    fn own(&self, dim: Dimension) -> Option<&Overrides> {
        self.worlds.realm(dim.world).map(|r| &r.config.own)
    }

    #[inline]
    pub fn rules(&self, dim: Dimension) -> Rules<'_> {
        Rules { own: self.own(dim).map_or(&[], |o| &o.gamerules), base: &self.gamerules }
    }

    /// Hardcore is always hard, whatever was set (`PrimaryLevelData.setDifficulty`).
    pub fn difficulty(&self, dim: Dimension) -> u8 {
        if self.settings.hardcore {
            return 3;
        }
        self.own(dim).and_then(|o| o.difficulty).unwrap_or(self.settings.difficulty)
    }

    pub fn pvp(&self, dim: Dimension) -> bool {
        self.own(dim).and_then(|o| o.pvp).unwrap_or(self.settings.pvp)
    }

    /// Whether the food bar goes down.
    pub fn hunger(&self, dim: Dimension) -> bool {
        self.own(dim).and_then(|o| o.hunger).unwrap_or(self.settings.hunger)
    }

    pub fn monsters_spawn(&self, dim: Dimension) -> bool {
        self.own(dim).and_then(|o| o.spawn_monsters).unwrap_or(self.settings.spawn_monsters)
    }

    pub fn animals_spawn(&self, dim: Dimension) -> bool {
        self.own(dim).and_then(|o| o.spawn_animals).unwrap_or(self.settings.spawn_animals)
    }

    pub fn nether_allowed(&self, dim: Dimension) -> bool {
        self.own(dim).and_then(|o| o.allow_nether).unwrap_or(self.settings.allow_nether)
    }

    pub fn view_distance(&self, dim: Dimension) -> i32 {
        self.own(dim).and_then(|o| o.view_distance).unwrap_or(self.settings.view_distance)
    }

    pub fn day_time(&self, dim: Dimension) -> i64 {
        self.worlds.realm(dim.world).map_or(self.meta.time_of_day, |r| r.day_time)
    }

    pub fn day_time_mut(&mut self, dim: Dimension) -> &mut i64 {
        match self.worlds.realm_mut(dim.world) {
            Some(r) => &mut r.day_time,
            None => &mut self.meta.time_of_day,
        }
    }

    pub fn weather(&self, dim: Dimension) -> &Weather {
        self.worlds.realm(dim.world).map_or(&self.state.weather, |r| &r.weather)
    }

    pub fn weather_mut(&mut self, dim: Dimension) -> &mut Weather {
        match self.worlds.realm_mut(dim.world) {
            Some(r) => &mut r.weather,
            None => &mut self.state.weather,
        }
    }

    pub fn raining(&self, dim: Dimension) -> bool {
        self.worlds.realm(dim.world).map_or(self.first_raining, |r| r.raining)
    }

    pub fn thundering(&self, dim: Dimension) -> bool {
        self.worlds.realm(dim.world).map_or(self.first_thundering, |r| r.thundering)
    }

    /// Whether it rains and thunders, which follows the weather within a tick.
    pub fn set_sky(&mut self, dim: Dimension, raining: bool, thundering: bool) {
        match self.worlds.realm_mut(dim.world) {
            Some(r) => (r.raining, r.thundering) = (raining, thundering),
            None => (self.first_raining, self.first_thundering) = (raining, thundering),
        }
    }

    pub fn border(&self, dim: Dimension) -> Option<Border> {
        self.worlds.realm(dim.world).map_or(self.state.border, |r| r.border)
    }

    pub fn set_border(&mut self, dim: Dimension, border: Border) {
        match self.worlds.realm_mut(dim.world) {
            Some(r) => r.border = Some(border),
            None => self.state.border = Some(border),
        }
    }

    /// `WorldBorder.isWithinBounds`: the corner of a block with the lowest coordinates counts.
    pub fn in_border(&self, dim: Dimension, p: BlockPos) -> bool {
        self.border(dim).is_none_or(|b| b.holds(p.x as f64, p.z as f64))
    }

    pub fn box_in_border(&self, dim: Dimension, b: &Aabb) -> bool {
        self.border(dim).is_none_or(|w| w.distance(b.min[0], b.min[2]) >= 0.0 && w.distance(b.max[0] - 1.0e-5, b.max[2] - 1.0e-5) >= 0.0)
    }

    pub fn fight(&self, dim: Dimension) -> Option<&Fight> {
        self.worlds.realm(dim.world).map_or(&self.state.fight, |r| &r.fight).as_deref()
    }

    pub fn fight_mut(&mut self, dim: Dimension) -> &mut Option<Box<Fight>> {
        match self.worlds.realm_mut(dim.world) {
            Some(r) => &mut r.fight,
            None => &mut self.state.fight,
        }
    }

    pub fn visits_mut(&mut self, dim: Dimension) -> &mut Visits {
        match self.worlds.realm_mut(dim.world) {
            Some(r) => &mut r.visits,
            None => &mut self.first_visits,
        }
    }

    pub fn sleep_mut(&mut self, dim: Dimension) -> &mut SleepStatus {
        match self.worlds.realm_mut(dim.world) {
            Some(r) => &mut r.sleep,
            None => &mut self.first_sleep,
        }
    }

    /// `Level.getSharedSpawnPos` of the World this dimension belongs to.
    pub fn spawn_point(&self, dim: Dimension) -> BlockPos {
        match self.worlds.realm(dim.world) {
            Some(r) => r.config.spawn.map_or_else(|| self.worlds.source(r.entry()).spawn(), |s| s.block()),
            None => self.world_spawn.map_or_else(|| self.worlds.first.source.spawn(), |s| BlockPos::new(s.0, s.1, s.2)),
        }
    }

    pub fn spawn_angle(&self, dim: Dimension) -> f32 {
        match self.worlds.realm(dim.world) {
            Some(r) => r.config.spawn.map_or(0.0, |s| s.yaw),
            None => self.world_spawn.map_or(0.0, |s| s.3),
        }
    }

    /// What a client has to hear when the World it comes to has other settings than the one it leaves.
    pub fn other_world_packets(&self, from: Dimension, to: Dimension, comp: Option<usize>) -> Vec<bytes::Bytes> {
        use crate::vanilla::gamerules::rule;
        use atomic_protocol::packets::{encode_game_event, encode_set_simulation_distance};
        let mut out = Vec::new();
        if self.view_distance(from) != self.view_distance(to) {
            out.push(encode_set_simulation_distance(self.view_distance(to).clamp(2, 10), comp));
        }
        let limited = self.rules(to).get_bool(rule::DO_LIMITED_CRAFTING);
        if limited != self.rules(from).get_bool(rule::DO_LIMITED_CRAFTING) {
            out.push(encode_game_event(12, limited as u8 as f32, comp));
        }
        out
    }

    /// The dimension a command is about: where `/execute` put it, or where the player is.
    pub fn command_dimension(&self, src: i32) -> Dimension {
        match &self.exec_source {
            Some(s) => s.dim,
            None => self.players.get(&src).map_or(Dimension::OVERWORLD, |p| p.dimension),
        }
    }

    /// Where players come into a World.
    pub fn entry(&self, world: World) -> Dimension {
        self.worlds.realm(world).map_or(Dimension::OVERWORLD, Realm::entry)
    }

    /// A dimension of a World that is there, by its name in commands.
    pub fn dimension_named(&self, name: &str) -> Option<Dimension> {
        Dimension::from_name(name).filter(|d| self.worlds.has(d.world))
    }

    /// Every World, the first one first.
    pub fn world_list(&self) -> impl Iterator<Item = World> + use<> {
        let more: Vec<World> = self.worlds.more.iter().map(|r| r.world).collect();
        std::iter::once(World::FIRST).chain(more)
    }

    /// Whether time passes in a World. Beside the first one they stand still while nobody is there.
    pub fn goes_on(&self, world: World) -> bool {
        world.is_first() || self.players.values().any(|p| p.dimension.world == world) || self.state.forced.iter().any(|f| f.0.world == world)
    }

    /// The dimensions of all Worlds.
    pub fn dimensions(&self) -> impl Iterator<Item = Dimension> + use<> {
        self.world_list().flat_map(World::dimensions)
    }
}

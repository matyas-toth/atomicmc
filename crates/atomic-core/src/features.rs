//! Parts of the game an Instance can do without (`feature_...` in its configuration). What is off does not run at all,
//! instead of being undone afterwards: a lobby pays nothing for weather it does not have.

use crate::messages::{Message, Name, say};
use crate::tenant::{TenantInner, TenantRuntime};
use crate::vanilla::damage_data::tag;
use crate::vanilla::gamerules::rule;
use crate::vanilla::weather::Weather;
use atomic_protocol::packets::{encode_game_event, encode_player_info_remove};
use atomic_world::source::{Land, LevelType, WorldSource};
use atomic_world::world_map::WorldMap;
use atomic_world::{ChunkPos, Dimension, DimensionKind, World};
use std::sync::{Arc, OnceLock};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Features {
    /// Only counts from the next time the Instance wakes up.
    pub world_generation: bool,
    pub combat: bool,
    pub weather: bool,
    pub time_cycle: bool,
    pub mob_ai: bool,
    pub advancements: bool,
    pub player_visibility: bool,
    /// Lines in the chat about who comes and goes.
    pub join_messages: bool,
}

impl Default for Features {
    fn default() -> Self {
        Self {
            world_generation: true,
            combat: true,
            weather: true,
            time_cycle: true,
            mob_ai: true,
            advancements: true,
            player_visibility: true,
            join_messages: true,
        }
    }
}

impl Features {
    /// Every feature with its name in the configuration.
    pub fn all(self) -> [(&'static str, bool); 8] {
        [
            ("feature_world_generation", self.world_generation),
            ("feature_combat", self.combat),
            ("feature_weather", self.weather),
            ("feature_time_cycle", self.time_cycle),
            ("feature_mob_ai", self.mob_ai),
            ("feature_advancements", self.advancements),
            ("feature_player_visibility", self.player_visibility),
            ("feature_join_messages", self.join_messages),
        ]
    }
}

/// Why a World with terrain cannot be made.
pub(crate) fn no_generation() -> Message {
    say!(
        "No terrain is generated in this Instance, because {} is off. The types {} and {}, schematics and imports work",
        Name("feature_world_generation"),
        Name("flat"),
        Name("empty")
    )
}

/// Why `/weather` does nothing.
pub(crate) fn no_weather() -> Message {
    say!("There is no weather in this Instance, because {} is off", Name("feature_weather"))
}

/// 32x32 chunks as a bit map: kind of the dimension, and where.
pub type Row = (u8, i32, i32, Vec<u32>);

/// Noon, where the sun stands still unless somebody chose another time.
const NOON: i64 = 6000;

/// A World whose terrain is not generated any more, and the chunks it had when that began.
#[derive(Default)]
pub struct Settled {
    land: [Land; 3],
    /// By kind; made when they are needed.
    sources: [OnceLock<Arc<WorldSource>>; 3],
}

impl Settled {
    /// `land` as it was saved. Without that, generating ended just now: then it is all chunks somebody has seen, and
    /// those with changes.
    pub fn new(
        land: Option<&[Row]>,
        seen: &[Row],
        changed: impl IntoIterator<Item = (DimensionKind, ChunkPos)>,
    ) -> Self {
        let mut all: [Land; 3] = Default::default();
        for (kind, x, z, bits) in land.unwrap_or(seen) {
            all[DimensionKind::from_u8(*kind) as usize].insert_map(*x, *z, bits);
        }
        if land.is_none() {
            // Players who joined got the chunks around them without a note.
            all = all.map(|l| l.without_holes());
            changed.into_iter().for_each(|(kind, c)| all[kind as usize].insert(c));
        }
        Self { land: all, sources: Default::default() }
    }

    pub fn rows(&self) -> Vec<Row> {
        let maps = self
            .land
            .iter()
            .enumerate()
            .flat_map(|(kind, l)| l.maps().into_iter().map(move |m| (kind as u8, m.0, m.1, m.2)));
        maps.collect()
    }

    fn source(
        &self,
        kind: DimensionKind,
        seed: u64,
        level: LevelType,
        map: Option<&Arc<WorldMap>>,
    ) -> Arc<WorldSource> {
        let make = || WorldSource::settled(kind, seed, level, map.cloned(), self.land[kind as usize].clone());
        self.sources[kind as usize].get_or_init(make).clone()
    }
}

/// Where the blocks of a dimension come from.
pub fn terrain(
    kind: DimensionKind,
    seed: u64,
    level: LevelType,
    map: Option<&Arc<WorldMap>>,
    settled: Option<&Settled>,
) -> Arc<WorldSource> {
    match (settled, map) {
        (Some(s), _) => s.source(kind, seed, level, map),
        (None, Some(map)) => WorldSource::with_map(kind, seed, level, map.clone()),
        (None, None) => WorldSource::get(kind, seed, level),
    }
}

impl TenantInner {
    #[inline]
    pub(crate) fn features(&self) -> Features {
        self.settings.features
    }

    /// Whether damage of this kind does nothing here. The void and `/kill` always do something, as they do to players
    /// in creative.
    #[inline]
    pub(crate) fn harmless(&self, tags: u64) -> bool {
        !self.settings.features.combat && tags & tag::BYPASSES_INVULNERABILITY == 0
    }

    /// The same for what does not live, such as boats and paintings. Builders still take it away: a player in creative
    /// with a blow of their own.
    pub(crate) fn harmless_to_things(&self, tags: u64, by: Option<i32>) -> bool {
        let builds = || by.and_then(|b| self.players.get(&b)).is_some_and(|p| p.gamemode == 1);
        self.harmless(tags) && !(tags & tag::IS_PLAYER_ATTACK != 0 && builds())
    }

    /// Whether the sun moves.
    pub(crate) fn sun_moves(&self, dim: Dimension) -> bool {
        self.settings.features.time_cycle && self.rules(dim).get_bool(rule::DO_DAYLIGHT_CYCLE)
    }

    /// Whether mobs come by themselves, apart from what the settings of the World say.
    pub(crate) fn mobs_come(&self, dim: Dimension) -> bool {
        self.settings.features.mob_ai && self.rules(dim).get_bool(rule::DO_MOB_SPAWNING)
    }

    /// Whether somebody chose the time of a World while its sun stands still.
    pub(crate) fn chosen_time(&mut self, dim: Dimension) -> &mut bool {
        match self.worlds.realm_mut(dim.world) {
            Some(r) => &mut r.time_chosen,
            None => &mut self.state.time_chosen,
        }
    }

    /// Make sun and sky of a World as they are without those features.
    pub(crate) fn settle_sky(&mut self, world: World) {
        let dim = world.dimension(DimensionKind::Overworld);
        let on = self.settings.features;
        if on.time_cycle {
            *self.chosen_time(dim) = false;
        } else if !*self.chosen_time(dim) {
            // Of the same day, so that nothing is lost if the sun goes on.
            let time = self.day_time_mut(dim);
            *time = time.div_euclid(24_000) * 24_000 + NOON;
        }
        if !on.weather {
            *self.weather_mut(dim) = Weather::default();
            self.set_sky(dim, false, false);
        }
    }
}

impl TenantRuntime {
    /// Take over other features while people are here. Terrain waits until the Instance wakes up again.
    pub(crate) fn follow_features(&self, g: &mut TenantInner, new: Features) {
        let old = g.settings.features;
        let new = Features { world_generation: old.world_generation, ..new };
        if new == old {
            return;
        }
        let rained: Vec<World> = g.world_list().filter(|w| g.raining(w.dimension(DimensionKind::Overworld))).collect();
        g.settings.features = new;
        if (new.weather, new.time_cycle) != (old.weather, old.time_cycle) {
            g.world_list().for_each(|w| g.settle_sky(w));
            self.sync_time(g);
            g.survival_dirty = true;
        }
        if !new.advancements && old.advancements {
            // Nobody is on the way to something any more, wherever they are when it goes on.
            g.players.values_mut().for_each(|p| p.adv.stop_watching());
        }
        if new.player_visibility != old.player_visibility {
            // Those in the world come and go with the tracker.
            let comp = self.compression();
            let all: Vec<_> = g.players.values().map(|p| p.uuid).collect();
            let everybody = crate::vanilla::player_sync::list_players(self, g.players.values(), comp);
            for p in g.players.values() {
                let others: Vec<_> = all.iter().copied().filter(|u| *u != p.uuid).collect();
                let _ = p.tx.try_send(if new.player_visibility { everybody.clone() } else { encode_player_info_remove(&others, comp) });
            }
        }
        if !new.weather && old.weather {
            let comp = self.compression();
            let clear = [(2, 0.0), (7, 0.0), (8, 0.0)].map(|(event, v)| encode_game_event(event, v, comp));
            for p in g.players.values().filter(|p| p.dimension.is_overworld() && rained.contains(&p.dimension.world)) {
                clear.iter().for_each(|packet| {
                    let _ = p.tx.try_send(packet.clone());
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn land_is_what_was_there_when_generating_ended() {
        // A player appeared at 0, 0 and saw a circle around that. The nine chunks in the middle came without a note.
        let mut seen = Land::default();
        for x in -4i32..=4 {
            for z in -4i32..=4 {
                if x.abs().max(z.abs()) > 1 {
                    seen.insert(ChunkPos::new(x, z));
                }
            }
        }
        let rows: Vec<Row> = seen.maps().into_iter().map(|(x, z, bits)| (1, x, z, bits)).collect();
        let s = Settled::new(None, &rows, [(DimensionKind::TheEnd, ChunkPos::new(90, 90))]);
        let nether = &s.land[1];
        assert!(nether.has(ChunkPos::new(0, 0)) && nether.has(ChunkPos::new(4, -4)));
        assert!(!nether.has(ChunkPos::new(5, 0)) && !nether.has(ChunkPos::new(-5, -5)));
        assert!(s.land[2].has(ChunkPos::new(90, 90)) && s.land[0].is_empty());
        // Later on only what was saved counts, whatever somebody sees or builds.
        let again = Settled::new(
            Some(&s.rows()),
            &[(0, 0, 0, vec![u32::MAX; 32])],
            [(DimensionKind::Overworld, ChunkPos::new(7, 7))],
        );
        assert_eq!(again.land, s.land);
    }
}

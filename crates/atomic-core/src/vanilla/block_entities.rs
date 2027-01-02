//! Block entities and their ticks (`Level.tickBlockEntities`). Only the kinds that do something
//! by themselves are visited, in the order they were placed.

use super::container::shrunk;
use super::nbt::{Compound, Tag};
use crate::combat::{effect_flag, ActiveEffect};
use crate::inventory::{BlockEntityState, BrewingStandState, FurnaceState};
use crate::tenant::{TenantInner, TenantRuntime};
use atomic_protocol::items::{item_name, ItemStack};
use atomic_protocol::packets::*;
use atomic_protocol::types::BlockPos;
use atomic_world::running::Running;
use atomic_world::sculk::Event;
use atomic_world::physics::Aabb;
use atomic_world::vredstone::tagged;
use atomic_world::worldgen::level::HeightmapKind;
use atomic_world::{blocks, vdata, ChunkPos, Dimension, World};
use rustc_hash::FxHashMap;
use std::collections::hash_map::Entry;
use std::ops::{Deref, DerefMut};

type Key = (Dimension, BlockPos);

#[derive(Debug, Clone, Copy, PartialEq)]
enum Ticker {
    Furnace,
    Brewing,
    Hopper,
    Beacon,
    Conduit,
    Spawner,
    Hive,
    Heart,
    Trial,
    Vault,
}

/// All block entities of a tenant. Whatever is added gets a look at the next tick to see whether
/// it needs ticking.
#[derive(Default)]
pub struct BlockEntities {
    map: FxHashMap<Key, BlockEntityState>,
    tickers: Vec<(Key, Ticker)>,
    fresh: Vec<Key>,
    /// `craftingTicksRemaining` of crafters at work.
    crafting: Vec<(Key, u8)>,
    /// Jukeboxes with a song: ticks played so far.
    songs: Vec<(Key, u32)>,
    /// Gateways that were used lately, and until when they rest.
    pub resting: FxHashMap<Key, i64>,
    /// Suspicious blocks somebody is brushing.
    pub brushing: FxHashMap<Key, super::brush::Brushing>,
    conduits: FxHashMap<Key, Conduit>,
    /// When vaults last refused something
    pub vault_fails: FxHashMap<Key, i64>,
    /// Creaking hearts at work
    pub hearts: FxHashMap<Key, crate::mob::creaking::Heart>,
    /// Hives nobody could get out of, and when they try again.
    pub hives: FxHashMap<Key, i64>,
}

/// A copy of all block entities to be saved.
#[derive(Default)]
pub struct BlockEntitySnapshot {
    first: Vec<Key>,
    all: Vec<(Key, BlockEntityState)>,
}

impl BlockEntitySnapshot {
    pub fn len(&self) -> usize {
        self.all.len()
    }

    pub fn is_empty(&self) -> bool {
        self.all.is_empty()
    }

    /// Bring over those of a World from an older copy.
    pub(crate) fn carry(&mut self, world: World, old: &mut Self) {
        self.all.extend(old.all.extract_if(.., |(k, _)| k.0.world == world));
    }

    /// Those that tick come first, in the order they tick.
    pub fn ordered(&self) -> impl Iterator<Item = (Key, &BlockEntityState)> {
        let ranks: FxHashMap<Key, usize> = self.first.iter().enumerate().rev().map(|(i, k)| (*k, i)).collect();
        let mut l: Vec<_> = self.all.iter().map(|(k, v)| (ranks.get(k).copied().unwrap_or(usize::MAX), *k, v)).collect();
        l.sort_by_key(|e| e.0);
        l.into_iter().map(|(_, k, v)| (k, v))
    }
}

#[derive(Default, Clone, Copy)]
struct Conduit {
    active: bool,
    next_ambient: i64,
    target: Option<i32>,
}

impl Deref for BlockEntities {
    type Target = FxHashMap<Key, BlockEntityState>;
    fn deref(&self) -> &Self::Target {
        &self.map
    }
}

impl DerefMut for BlockEntities {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.map
    }
}

impl From<Vec<(Key, BlockEntityState)>> for BlockEntities {
    fn from(l: Vec<(Key, BlockEntityState)>) -> Self {
        let mut b = BlockEntities::default();
        l.into_iter().for_each(|(k, v)| {
            b.insert(k, v);
        });
        b
    }
}

impl BlockEntities {
    /// Everything of a World that is not there any more.
    pub fn forget(&mut self, world: World) {
        let stays = |k: &Key| k.0.world != world;
        self.map.retain(|k, _| stays(k));
        self.tickers.retain(|t| stays(&t.0));
        self.fresh.retain(stays);
        self.crafting.retain(|c| stays(&c.0));
        self.songs.retain(|s| stays(&s.0));
        self.resting.retain(|k, _| stays(k));
        self.brushing.retain(|k, _| stays(k));
        self.conduits.retain(|k, _| stays(k));
        self.vault_fails.retain(|k, _| stays(k));
        self.hearts.retain(|k, _| stays(k));
        self.hives.retain(|k, _| stays(k));
    }

    pub fn insert(&mut self, k: Key, v: BlockEntityState) -> Option<BlockEntityState> {
        let old = self.map.insert(k, v);
        if old.is_none() {
            self.fresh.push(k);
        }
        old
    }

    pub fn entry(&mut self, k: Key) -> Entry<'_, Key, BlockEntityState> {
        let e = self.map.entry(k);
        if matches!(e, Entry::Vacant(_)) {
            self.fresh.push(k);
        }
        e
    }

    pub fn remove(&mut self, k: &Key) -> Option<BlockEntityState> {
        self.resting.remove(k);
        self.brushing.remove(k);
        let old = self.map.remove(k)?;
        self.tickers.retain(|t| t.0 != *k);
        self.fresh.retain(|t| t != k);
        self.crafting.retain(|t| t.0 != *k);
        self.songs.retain(|t| t.0 != *k);
        self.conduits.remove(k);
        self.hives.remove(k);
        self.hearts.remove(k);
        self.vault_fails.remove(k);
        Some(old)
    }

    /// Everything in the wanted Worlds, ticking ones first and in their order.
    pub fn snapshot(&self, wanted: impl Fn(World) -> bool) -> BlockEntitySnapshot {
        BlockEntitySnapshot {
            first: self.tickers.iter().map(|t| t.0).chain(self.fresh.iter().copied()).collect(),
            all: self.map.iter().filter(|(k, _)| wanted(k.0.world)).map(|(k, v)| (*k, v.clone())).collect(),
        }
    }

    /// A crafter shows for a while that it has crafted.
    pub fn crafting(&mut self, dim: Dimension, pos: BlockPos, ticks: u8) {
        self.crafting.retain(|c| c.0 != (dim, pos));
        self.crafting.push(((dim, pos), ticks));
    }

    /// `craftingTicksRemaining`
    pub fn crafting_left(&self, k: &Key) -> u8 {
        self.crafting.iter().find(|c| c.0 == *k).map_or(0, |c| c.1)
    }

    /// How long the song of a jukebox has been playing.
    pub fn song_ticks(&self, k: &Key) -> Option<u32> {
        self.songs.iter().find(|c| c.0 == *k).map(|c| c.1)
    }

    /// A song begins or ends.
    pub fn playing(&mut self, dim: Dimension, pos: BlockPos, on: bool) {
        self.songs.retain(|c| c.0 != (dim, pos));
        if on {
            self.songs.push(((dim, pos), 0));
        }
    }

    pub(crate) fn save_running(&self, dim: Dimension, out: &mut Running) {
        out.songs.extend(self.songs.iter().filter(|s| s.0.0 == dim).map(|((_, p), n)| (p.x, p.y, p.z, *n)));
        out.crafters.extend(self.crafting.iter().filter(|c| c.0.0 == dim).map(|((_, p), n)| (p.x, p.y, p.z, *n)));
    }

    /// Songs and crafters go on after the world was loaded.
    pub(crate) fn go_on(&mut self, dim: Dimension, r: Running) {
        self.songs.extend(r.songs.into_iter().map(|(x, y, z, n)| ((dim, BlockPos::new(x, y, z)), n)));
        self.crafting.extend(r.crafters.into_iter().map(|(x, y, z, n)| ((dim, BlockPos::new(x, y, z)), n)));
    }

    pub(crate) fn is_running(&self) -> bool {
        !self.songs.is_empty() || !self.crafting.is_empty()
    }

    fn is_idle(&self) -> bool {
        self.tickers.is_empty() && self.fresh.is_empty() && self.crafting.is_empty() && self.songs.is_empty()
    }
}

fn state_name(st: u16) -> &'static str {
    atomic_data::block_def_for_state(st).name
}

fn with(st: u16, k: &str, v: bool) -> u16 {
    atomic_data::block_state::with_property(st, k, if v { "true" } else { "false" }).unwrap_or(st)
}

fn name(s: &ItemStack) -> &'static str {
    if s.is_empty() {
        "air"
    } else {
        item_name(s.item_id)
    }
}

impl FurnaceState {
    /// `getTotalCookTime`
    fn total_time(&self) -> u16 {
        let base = atomic_data::match_cooking(self.station, self.input.item_id.max(0) as u16).filter(|_| !self.input.is_empty());
        base.map_or(if self.station == 0 { 200 } else { 100 }, |r| r.cook_ticks)
    }

    /// `setItem` for each of input, fuel and output.
    pub fn set_items(&mut self, s: &[ItemStack]) {
        let old = self.input;
        (self.input, self.fuel, self.output) = (s[0], s[1], s[2]);
        if old != s[0] && (s[0].is_empty() || !old.can_stack_with(&s[0])) {
            self.cook_total_time = self.total_time();
            self.cook_time_spent = 0;
        }
    }

    fn result(&self) -> Option<ItemStack> {
        if self.input.is_empty() {
            return None;
        }
        let r = atomic_data::match_cooking(self.station, self.input.item_id as u16)?;
        let out = ItemStack::new(r.output_id as i32, 1);
        let fits = self.output.is_empty() || self.output.can_stack_with(&out) && self.output.count < out.max_stack_size();
        fits.then_some(out)
    }

    /// `AbstractFurnaceBlockEntity.serverTick`: whether anything but the timers changed.
    pub fn tick(&mut self) -> bool {
        let was_lit = self.is_lit();
        let mut changed = false;
        self.lit_time_remaining = self.lit_time_remaining.saturating_sub(1);
        if self.is_lit() || !self.fuel.is_empty() && !self.input.is_empty() {
            if !self.is_lit() && self.result().is_some() {
                let burn = atomic_protocol::items::fuel_burn_ticks(self.fuel.item_id).unwrap_or(0);
                let burn = if self.station == 0 { burn } else { burn / 2 };
                self.lit_time_remaining = burn;
                self.lit_total_time = burn;
                if burn > 0 {
                    changed = true;
                    let rest = atomic_data::item_def(self.fuel.item_id as u16).crafting_remainder;
                    self.fuel = shrunk(&self.fuel, 1);
                    if self.fuel.is_empty() && rest != 0 {
                        self.fuel = ItemStack::new(rest as i32, 1);
                    }
                }
            }
            match self.result().filter(|_| self.is_lit()) {
                Some(out) => {
                    if self.cook_time_spent == 0 {
                        self.cook_total_time = self.total_time();
                    }
                    self.cook_time_spent += 1;
                    if self.cook_time_spent >= self.cook_total_time {
                        self.cook_time_spent = 0;
                        self.cook_total_time = self.total_time();
                        let id = self.input.item_id as u16;
                        if name(&self.input) == "wet_sponge" && name(&self.fuel) == "bucket" {
                            if let Some(w) = atomic_data::item_id_by_name("water_bucket") {
                                self.fuel = ItemStack::new(w as i32, 1);
                            }
                        }
                        self.input = shrunk(&self.input, 1);
                        if self.output.is_empty() {
                            self.output = out;
                        } else {
                            self.output.count += 1;
                        }
                        match self.recipes.iter_mut().find(|r| r.0 == id) {
                            Some(r) => r.1 += 1,
                            None => self.recipes.push((id, 1)),
                        }
                        changed = true;
                    }
                }
                None => self.cook_time_spent = 0,
            }
        } else if self.cook_time_spent > 0 {
            self.cook_time_spent = self.cook_time_spent.saturating_sub(2).min(self.cook_total_time);
        }
        changed || was_lit != self.is_lit()
    }
}

/// `PotionBrewing.mix`, `None` when nothing happens.
fn mix(bottle: &ItemStack, with: &ItemStack) -> Option<ItemStack> {
    if bottle.is_empty() || with.is_empty() {
        return None;
    }
    let to = |n: &str| {
        let mut b = *bottle;
        b.item_id = atomic_data::item_id_by_name(n)? as i32;
        Some(b)
    };
    match (name(bottle), name(with)) {
        ("potion", "gunpowder") => to("splash_potion"),
        ("splash_potion", "dragon_breath") => to("lingering_potion"),
        ("potion" | "splash_potion" | "lingering_potion", _) => {
            let p = atomic_data::match_brewing(bottle.potion()?, with.item_id as u16)?;
            let mut b = *bottle;
            b.set_potion(Some(p));
            Some(b)
        }
        _ => None,
    }
}

impl BrewingStandState {
    /// `BrewingStandBlockEntity.serverTick`: (contents changed, finished a brew).
    pub fn tick(&mut self) -> (bool, bool) {
        let mut changed = false;
        if self.fuel_charges == 0 && vdata::tag("item", "brewing_fuel").contains(&name(&self.slots[4])) {
            self.fuel_charges = 20;
            self.slots[4] = shrunk(&self.slots[4], 1);
            changed = true;
        }
        let with = self.slots[3];
        let brewable = (0..3).any(|i| mix(&self.slots[i], &with).is_some());
        let mut done = false;
        if self.brew_time > 0 {
            self.brew_time -= 1;
            if self.brew_time == 0 && brewable {
                for b in &mut self.slots[..3] {
                    *b = mix(b, &with).unwrap_or(*b);
                }
                self.slots[3] = shrunk(&with, 1);
                done = true;
            } else if !brewable || with.item_id != self.ingredient {
                self.brew_time = 0;
            }
            changed = true;
        } else if brewable && self.fuel_charges > 0 {
            self.fuel_charges -= 1;
            self.brew_time = 400;
            self.ingredient = with.item_id;
            changed = true;
        }
        (changed, done)
    }
}

/// Block entities tick where the world does: near players and in chunks that stay loaded.
pub(crate) fn ticks_here(g: &TenantInner, dim: Dimension, pos: BlockPos) -> bool {
    let c = ChunkPos::from_block(pos.x, pos.z);
    let near = |x: f64, z: f64| {
        let p = ChunkPos::from_block(x.floor() as i32, z.floor() as i32);
        (p.x - c.x).abs().max((p.z - c.z).abs()) <= g.view_distance(dim).clamp(2, 10)
    };
    g.players.values().any(|p| p.dimension == dim && near(p.x, p.z)) || g.world_for(dim).is_some_and(|w| w.running.contains_key(&c))
}

/// Tell the worlds where chunks tick, as [`ticks_here`] has it.
pub(crate) fn find_ticking(g: &mut TenantInner) {
    let chunk = |x: f64, z: f64| ChunkPos::from_block(x.floor() as i32, z.floor() as i32);
    let all: Vec<(Dimension, ChunkPos, i32)> =
        g.players.values().map(|p| (p.dimension, chunk(p.x, p.z), g.view_distance(p.dimension).clamp(2, 10))).collect();
    let players: Vec<(Dimension, [f64; 2])> = g.players.values().filter(|p| p.gamemode != 3).map(|p| (p.dimension, [p.x, p.z])).collect();
    for w in g.worlds.all_mut() {
        w.players.clear();
        w.players.extend(players.iter().filter(|p| p.0 == w.dimension).map(|p| p.1));
        w.ticking.clear();
        w.ticking.extend(all.iter().filter(|t| t.0 == w.dimension).map(|t| (t.1, t.2)));
    }
    find_running(g);
}

/// Chunks that something other than a player keeps loaded (`TicketType`), as [`TenantInner::tickets`] has them.
#[derive(Default)]
pub struct Tickets {
    /// What `running` of the worlds was made from: a chunk, and how far around it entities tick.
    held: Vec<(Dimension, ChunkPos, i32)>,
    /// Those that run out, and when.
    short: Vec<(Dimension, ChunkPos, i32, i64)>,
    /// Chunks where entities tick that have not been generated yet.
    missing: Vec<(Dimension, ChunkPos)>,
}

impl Tickets {
    /// `addTicketWithRadius` for some ticks.
    pub fn add(&mut self, dim: Dimension, c: ChunkPos, radius: i32, until: i64) {
        match self.short.iter_mut().find(|t| (t.0, t.1, t.2) == (dim, c, radius)) {
            Some(t) => t.3 = t.3.max(until),
            None => self.short.push((dim, c, radius, until)),
        }
    }

    /// A World was unloaded.
    pub fn forget(&mut self, world: atomic_world::World) {
        self.short.retain(|t| t.0.world != world);
        self.missing.retain(|m| m.0.world != world);
    }

    /// Whether a chunk is loaded without a player: around those with ticking blocks there is one more.
    pub fn loads(&self, dim: Dimension, c: ChunkPos) -> bool {
        self.held.iter().any(|h| h.0 == dim && (h.1.x - c.x).abs().max((h.1.z - c.z).abs()) <= h.2 + 2)
    }
}

/// Entities tick within the radius of a ticket, blocks one chunk further.
fn find_running(g: &mut TenantInner) {
    let now = g.meta.world_age;
    // Pearls keep the chunks around them going while their owner is there.
    for i in 0..g.arrows.len() {
        let a = &g.arrows[i];
        if matches!(a.kind, crate::mob_ai::ProjectileKind::EnderPearl) && g.players.contains_key(&a.shooter_id) {
            let c = ChunkPos::from_block(a.x.floor() as i32, a.z.floor() as i32);
            g.tickets.add(a.dimension, c, 0, now + 40);
        }
    }
    g.tickets.short.retain(|t| t.3 > now);
    let mut held: Vec<(Dimension, ChunkPos, i32)> = g.state.forced.iter().map(|(dim, x, z)| (*dim, ChunkPos::new(*x, *z), 0)).collect();
    let radius = g.rules(Dimension::OVERWORLD).get_int(super::gamerules::rule::SPAWN_CHUNK_RADIUS);
    if radius > 0 {
        let s = g.spawn_point(Dimension::OVERWORLD);
        held.push((Dimension::OVERWORLD, ChunkPos::from_block(s.x, s.z), radius - 1));
    }
    held.extend(g.tickets.short.iter().map(|t| (t.0, t.1, t.2)));
    held.retain(|h| h.0.world.is_first() || g.worlds.realm(h.0.world).is_some());
    // A dimension may have been made, or loaded again, since then.
    let new = |h: &(Dimension, ChunkPos, i32)| g.worlds.get(h.0).is_none_or(|w| w.running.is_empty());
    if held != g.tickets.held || held.iter().any(new) {
        for h in &held {
            g.worlds.get_mut(h.0);
        }
        g.tickets.missing.clear();
        for w in g.worlds.all_mut() {
            w.running.clear();
            for (_, c, r) in held.iter().filter(|t| t.0 == w.dimension) {
                for x in -r - 1..=r + 1 {
                    for z in -r - 1..=r + 1 {
                        *w.running.entry(ChunkPos::new(c.x + x, c.z + z)).or_default() |= x.abs().max(z.abs()) <= *r;
                    }
                }
            }
            // One area after the other. Neighbors share most of the work of making them, which is not kept forever.
            let mut missing: Vec<ChunkPos> = w.running.iter().filter(|r| *r.1).map(|r| *r.0).collect();
            missing.sort_by_key(|c| (c.x >> 5, c.z >> 5));
            g.tickets.missing.extend(missing.into_iter().map(|c| (w.dimension, c)));
        }
        g.tickets.held = held;
        g.unpin_unseen();
    }
}

/// Generate what is missing of the chunks that run without a player, a few at a time. Those that have come and may
/// still lack their animals are returned.
pub(crate) fn bring_running(g: &mut TenantInner) -> Vec<(Dimension, ChunkPos)> {
    const AT_ONCE: usize = 16;
    let mut come = Vec::new();
    let mut waiting = 0;
    let TenantInner { tickets, worlds, .. } = g;
    tickets.missing.retain(|(dim, c)| {
        if waiting >= AT_ONCE {
            return true;
        }
        let w = worlds.get_mut(*dim);
        if !w.pinned.contains_key(c) {
            let Some(base) = w.source.request(*c) else {
                waiting += 1;
                return true;
            };
            w.pinned.insert(*c, base);
        }
        come.push((*dim, *c));
        false
    });
    come
}

impl TenantRuntime {
    pub(crate) fn tick_block_entities(&self, g: &mut TenantInner) {
        if g.block_entities.is_idle() {
            return;
        }
        // Nothing ticks in Worlds nobody is in, and there can be thousands of these.
        let mut later = std::mem::take(&mut g.block_entities.fresh);
        let mut now = Vec::new();
        later.retain(|k| {
            let wait = g.world_for(k.0).is_some_and(|w| w.is_idle());
            if !wait {
                now.push(*k);
            }
            wait
        });
        g.block_entities.fresh = later;
        for k in now {
            let t = match g.block_entities.get(&k) {
                Some(BlockEntityState::Furnace(_)) => Ticker::Furnace,
                Some(BlockEntityState::BrewingStand(_)) => Ticker::Brewing,
                Some(BlockEntityState::Hopper(_)) => Ticker::Hopper,
                Some(BlockEntityState::Beacon(_)) => Ticker::Beacon,
                // What is there is only known once the chunk is, and that is not needed before somebody comes near.
                Some(BlockEntityState::Generic) if g.world_for(k.0).is_none_or(|w| !w.awake(k.1.x as f64, k.1.z as f64)) => {
                    g.block_entities.fresh.push(k);
                    continue;
                }
                Some(BlockEntityState::Generic) => match state_name(g.world_for_mut(k.0).get_block(k.1)) {
                    "conduit" => Ticker::Conduit,
                    "creaking_heart" => Ticker::Heart,
                    "trial_spawner" => Ticker::Trial,
                    "vault" => Ticker::Vault,
                    "spawner" => Ticker::Spawner,
                    "beehive" | "bee_nest" => Ticker::Hive,
                    _ => continue,
                },
                _ => continue,
            };
            g.block_entities.tickers.push((k, t));
        }
        let interner = self.interner.clone();
        for ((dim, pos), n) in std::mem::take(&mut g.block_entities.crafting) {
            if n > 1 {
                g.block_entities.crafting.push(((dim, pos), n - 1));
                continue;
            }
            let st = g.world_for_mut(dim).get_block(pos);
            if state_name(st) == "crafter" {
                self.set_state(g, dim, &interner, pos, with(st, "crafting", false), 3);
            }
        }
        self.tick_songs(g);
        let here: Vec<_> = g.block_entities.tickers.iter().filter(|(k, _)| ticks_here(g, k.0, k.1)).copied().collect();
        for (k, t) in here {
            let (dim, pos) = k;
            match t {
                Ticker::Hopper => self.tick_hopper(g, dim, pos),
                Ticker::Furnace => {
                    let Some(BlockEntityState::Furnace(f)) = g.block_entities.get_mut(&k) else { continue };
                    if f.lit_time_remaining == 0 && f.cook_time_spent == 0 && (f.input.is_empty() || f.fuel.is_empty()) {
                        continue;
                    }
                    let was = f.is_lit();
                    let changed = f.tick();
                    let lit = f.is_lit();
                    g.survival_dirty = true;
                    if was != lit {
                        let st = with(g.world_for_mut(dim).get_block(pos), "lit", lit);
                        self.set_state(g, dim, &interner, pos, st, 3);
                    }
                    if changed {
                        self.block_entity_changed_locked(g, dim, pos, &interner);
                    }
                }
                Ticker::Brewing => self.tick_brewing(g, dim, pos),
                Ticker::Beacon => self.tick_beacon(g, dim, pos),
                Ticker::Conduit => self.tick_conduit(g, dim, pos),
                Ticker::Spawner => self.tick_spawner(g, dim, pos, None),
                Ticker::Hive => self.tick_hive(g, dim, pos),
                Ticker::Heart => self.tick_heart(g, dim, pos),
                Ticker::Trial => self.tick_trial_spawner(g, dim, pos),
                Ticker::Vault => self.tick_vault(g, dim, pos),
            }
        }
    }

    fn tick_brewing(&self, g: &mut TenantInner, dim: Dimension, pos: BlockPos) {
        let interner = self.interner.clone();
        let Some(BlockEntityState::BrewingStand(b)) = g.block_entities.get_mut(&(dim, pos)) else { return };
        let had = b.slots[3];
        let (changed, done) = b.tick();
        let bottles = [0, 1, 2].map(|i| !b.slots[i].is_empty());
        if done {
            // dragon breath leaves its bottle, but only while there is more of it
            let rest = atomic_data::item_def(had.item_id.max(0) as u16).crafting_remainder;
            if rest != 0 && had.count > 1 {
                self.drop_contents(g, dim, pos, &[ItemStack::new(rest as i32, 1)]);
            }
            g.level_event(dim, 1035, pos, 0, false, self.compression());
        }
        if changed {
            g.survival_dirty = true;
            self.block_entity_changed_locked(g, dim, pos, &interner);
        }
        let st = g.world_for_mut(dim).get_block(pos);
        let ns = (0..3).fold(st, |s, i| with(s, ["has_bottle_0", "has_bottle_1", "has_bottle_2"][i], bottles[i]));
        if ns != st {
            self.set_state(g, dim, &interner, pos, ns, 2);
        }
    }

    pub(crate) fn sound_at(&self, g: &TenantInner, dim: Dimension, pos: BlockPos, sound: &str) {
        let at = (pos.x as f64 + 0.5, pos.y as f64 + 0.5, pos.z as f64 + 0.5);
        g.play_sound(dim, at, sound, 4, 1.0, 1.0, None, self.compression());
    }

    // -----------------------------------------------------------------------------------------
    // Jukeboxes
    // -----------------------------------------------------------------------------------------

    /// `JukeboxSongPlayer.tick`
    fn tick_songs(&self, g: &mut TenantInner) {
        for (k, t) in std::mem::take(&mut g.block_entities.songs) {
            let (dim, pos) = k;
            let disc = self.be_item(g, dim, pos, "RecordItem");
            let song = super::traits::name(&disc, "jukebox_playable").unwrap_or_default();
            let length = vdata::get(&format!("jukebox_song/{song}")).and_then(|s| s["length_in_seconds"].as_f64()).unwrap_or(0.0);
            // hasFinished: the length and one second
            if t as f64 >= (length * 20.0).ceil() + 20.0 {
                g.block_event(dim, Event::JukeboxStopPlay, pos, -1);
                g.level_event(dim, 1011, pos, 0, false, self.compression());
                let interner = self.interner.clone();
                self.world_act(g, dim, &interner, |w, cx| {
                    let b = atomic_data::state_to_block_id(w.get_block(pos));
                    w.emitted.remove(&pos);
                    atomic_world::vredstone::update_neighbors_at(w, cx, pos, b);
                });
                crate::mob::beasts::hear_music(g, dim, pos, false);
                continue;
            }
            if t % 20 == 0 {
                g.block_event(dim, Event::JukeboxPlay, pos, -1);
                crate::mob::beasts::hear_music(g, dim, pos, true);
                let at = [pos.x as f64 + 0.5, pos.y as f64 + 1.2f32 as f64, pos.z as f64 + 0.5];
                let note = g.world_for_mut(dim).rand_int(4) as f32 / 24.0;
                self.send_particles(g, dim, "note", at, 0, [note, 0.0, 0.0], 1.0);
            }
            g.block_entities.songs.push((k, t + 1));
        }
    }

    // -----------------------------------------------------------------------------------------
    // Beacons
    // -----------------------------------------------------------------------------------------

    /// `BeaconBlockEntity.tick`
    fn tick_beacon(&self, g: &mut TenantInner, dim: Dimension, pos: BlockPos) {
        let now = g.meta.world_age;
        let min_y = dim.min_y();
        let Some(BlockEntityState::Beacon(b)) = g.block_entities.get(&(dim, pos)) else { return };
        let mut b = b.clone();
        let w = g.world_for_mut(dim);
        if b.check_y < pos.y {
            b.checking = false;
            b.check_y = pos.y - 1;
        }
        let top = w.height(HeightmapKind::WorldSurface, pos.x, pos.z);
        for _ in 0..10 {
            let y = b.check_y + 1;
            if y > top {
                break;
            }
            let st = w.get_block(BlockPos::new(pos.x, y, pos.z));
            let n = state_name(st);
            let coloured = n == "beacon" || n.ends_with("stained_glass") || n.ends_with("stained_glass_pane");
            if coloured {
                b.checking = true;
            } else if !b.checking || atomic_data::state_opacity(st) >= 15 && n != "bedrock" {
                b.checking = false;
                b.check_y = top;
                break;
            }
            b.check_y = y;
        }
        let was = b.level;
        let mut sounds: Vec<&str> = Vec::new();
        let mut effects = Vec::new();
        if now % 80 == 0 {
            if b.beam {
                b.level = base_levels(w, pos);
            }
            if b.level > 0 && b.beam {
                let l = b.level as i32;
                let ticks = (9 + l * 2) * 20;
                if b.primary_effect >= 0 {
                    effects.push((b.primary_effect, (l >= 4 && b.primary_effect == b.secondary_effect) as u8, ticks));
                    if l >= 4 && b.secondary_effect >= 0 && b.secondary_effect != b.primary_effect {
                        effects.push((b.secondary_effect, 0, ticks));
                    }
                }
                sounds.push("block.beacon.ambient");
            }
        }
        if b.check_y >= top {
            b.check_y = min_y - 1;
            b.beam = b.checking;
            match (was > 0, b.level > 0) {
                (false, true) => {
                    sounds.push("block.beacon.activate");
                    let l = b.level as f64;
                    let at = [pos.x as f64 + 0.5, pos.y as f64 - 1.5, pos.z as f64 + 0.5];
                    self.criterion_near(g, dim, at, [10.8, 3.4, 10.8], "construct_beacon", &|_, w, _| super::advancements::within(&w["level"], l));
                }
                (true, false) => sounds.push("block.beacon.deactivate"),
                _ => {}
            }
        }
        let range = (b.level as i32 * 10 + 10) as f64;
        g.survival_dirty |= was != b.level;
        g.block_entities.map.insert((dim, pos), BlockEntityState::Beacon(b));
        if !effects.is_empty() {
            let at = [pos.x as f64, pos.y as f64, pos.z as f64];
            let mut area = Aabb { min: at.map(|v| v - range), max: at.map(|v| v + 1.0 + range) };
            area.max[1] += (dim.max_y() + 1 - min_y) as f64;
            for p in g.players.values_mut().filter(|p| p.dimension == dim && p.gamemode != 3) {
                if !super::player_move::bb(p).intersects(&area) {
                    continue;
                }
                for (id, amplifier, duration_ticks) in &effects {
                    p.vitals.effects.add_effect(ActiveEffect {
                        effect_id: *id as u8,
                        amplifier: *amplifier,
                        duration_ticks: *duration_ticks,
                        flags: effect_flag::SHOWN | effect_flag::AMBIENT,
                    });
                }
            }
        }
        sounds.into_iter().for_each(|s| self.sound_at(g, dim, pos, s));
    }

    // -----------------------------------------------------------------------------------------
    // Conduits
    // -----------------------------------------------------------------------------------------

    /// `ConduitBlockEntity.serverTick`
    fn tick_conduit(&self, g: &mut TenantInner, dim: Dimension, pos: BlockPos) {
        let now = g.meta.world_age;
        let mut c = g.block_entities.conduits.get(&(dim, pos)).copied().unwrap_or_default();
        if now % 40 == 0 {
            let frame = conduit_frame(g.world_for_mut(dim), pos);
            let on = frame >= 16;
            if on != c.active {
                self.sound_at(g, dim, pos, if on { "block.conduit.activate" } else { "block.conduit.deactivate" });
            }
            c.active = on;
            if on {
                self.conduit_power(g, dim, pos, frame / 7 * 16);
                self.conduit_attack(g, dim, pos, &mut c, frame >= 42);
            }
        }
        if c.active {
            if now % 80 == 0 {
                self.sound_at(g, dim, pos, "block.conduit.ambient");
            }
            if now > c.next_ambient {
                c.next_ambient = now + 60 + g.world_for_mut(dim).rand_int(40) as i64;
                self.sound_at(g, dim, pos, "block.conduit.ambient.short");
            }
        }
        g.block_entities.conduits.insert((dim, pos), c);
    }

    fn conduit_power(&self, g: &mut TenantInner, dim: Dimension, pos: BlockPos, range: i32) {
        let Some(id) = atomic_data::STATUS_EFFECTS.iter().find(|d| d.name == "conduit_power").map(|d| d.id) else { return };
        let ids: Vec<i32> = g.players.values().filter(|p| p.dimension == dim && p.gamemode != 3).map(|p| p.entity_id).collect();
        for eid in ids {
            let p = &g.players[&eid];
            if closer(pos, [p.x, p.y, p.z], range) && self.wet(g, eid) {
                if let Some(p) = g.players.get_mut(&eid) {
                    p.vitals.effects.add_effect(ActiveEffect {
                        effect_id: id,
                        amplifier: 0,
                        duration_ticks: 260,
                        flags: effect_flag::SHOWN | effect_flag::AMBIENT,
                    });
                }
            }
        }
    }

    fn conduit_attack(&self, g: &mut TenantInner, dim: Dimension, pos: BlockPos, c: &mut Conduit, hunting: bool) {
        let old = c.target;
        let near = |m: &crate::mob_ai::WorldMob| closer(pos, [m.x, m.y, m.z], 8);
        c.target = match old.filter(|_| hunting) {
            None if hunting => {
                let b = Aabb {
                    min: [pos.x as f64 - 8.0, pos.y as f64 - 8.0, pos.z as f64 - 8.0],
                    max: [pos.x as f64 + 9.0, pos.y as f64 + 9.0, pos.z as f64 + 9.0],
                };
                let found: Vec<i32> = (0..g.mobs.len())
                    .filter(|i| {
                        let m = &g.mobs[*i];
                        m.dimension == dim && m.health > 0.0 && m.def().category == atomic_data::MobCategory::Monster && {
                            let d = m.def();
                            Aabb::of_entity(m.x, m.y, m.z, d.width as f64, d.height as f64).intersects(&b)
                        }
                    })
                    .filter(|i| {
                        let m = &g.mobs[*i];
                        let at = BlockPos::new(m.x.floor() as i32, m.y.floor() as i32, m.z.floor() as i32);
                        g.world_for(dim).is_some_and(|w| blocks::is_water_or_waterlogged(w.get_block(at)) || atomic_world::behavior::raining_at(w, at))
                    })
                    .map(|i| g.mobs[i].entity_id)
                    .collect();
                if found.is_empty() {
                    None
                } else {
                    Some(found[g.world_for_mut(dim).rand_int(found.len() as u32) as usize])
                }
            }
            t => t.filter(|t| g.mobs.iter().any(|m| m.entity_id == *t && m.health > 0.0 && near(m))),
        };
        if let Some(i) = c.target.and_then(|t| g.mobs.iter().position(|m| m.entity_id == t)) {
            let at = (g.mobs[i].x, g.mobs[i].y, g.mobs[i].z);
            let r = self.hurt_mob_at(g, i, 4.0, super::living::damage_id("magic"), &super::player_hurt::Blame::default());
            g.play_sound(dim, at, "block.conduit.attack.target", 4, 1.0, 1.0, None, self.compression());
            if r.died {
                let now = g.meta.world_age as u64;
                self.kill_mob_locked(g, i, None, now);
            }
        }
        if c.target != old {
            let uuid = c.target.and_then(|t| g.mobs.iter().find(|m| m.entity_id == t)).map(|m| m.uuid);
            let e = g.block_entity_extra.entry((dim, pos)).or_default();
            match uuid {
                Some(u) => {
                    e.put("Target", super::entity_nbt::uuid_tag(u));
                }
                None => {
                    e.remove("Target");
                }
            }
            g.block_changed(dim, pos);
        }
    }

    // -----------------------------------------------------------------------------------------
    // Mob spawners
    // -----------------------------------------------------------------------------------------

    /// `BaseSpawner.serverTick` of the block at `pos`, or of the minecart that is there
    pub(crate) fn tick_spawner(&self, g: &mut TenantInner, dim: Dimension, pos: BlockPos, cart: Option<i32>) {
        let e = spawner_data(g, dim, pos, cart);
        let num = |k: &str, d: f64| e.get(k).and_then(Tag::as_f64).unwrap_or(d);
        let (count, most, range) = (num("SpawnCount", 4.0) as i32, num("MaxNearbyEntities", 6.0) as usize, num("SpawnRange", 4.0));
        if count <= 0 || most == 0 {
            return;
        }
        let reach = num("RequiredPlayerRange", 16.0);
        let c = [pos.x as f64 + 0.5, pos.y as f64 + 0.5, pos.z as f64 + 0.5];
        let near = g.players.values().any(|p| {
            p.dimension == dim
                && p.gamemode != 3
                && !p.vitals.is_dead
                && (reach < 0.0 || (p.x - c[0]).powi(2) + (p.y - c[1]).powi(2) + (p.z - c[2]).powi(2) < reach * reach)
        });
        if !near {
            return;
        }
        let mut delay = num("Delay", 20.0) as i32;
        if delay < -1 {
            delay = self.spawner_delay(g, dim, pos, cart, &e);
        }
        if delay > 0 {
            spawner_mut(g, dim, pos, cart).put("Delay", Tag::Short((delay - 1) as i16));
            return;
        }
        let e = spawner_data(g, dim, pos, cart);
        let data = match e.get("SpawnData").and_then(Tag::as_compound) {
            Some(d) => d.clone(),
            None => {
                let d = pick_potential(g, dim, &e).unwrap_or_default();
                spawner_mut(g, dim, pos, cart).put("SpawnData", Tag::Compound(d.clone()));
                d
            }
        };
        let entity = data.get("entity").and_then(Tag::as_compound).cloned().unwrap_or_default();
        let kind = entity.get("id").and_then(Tag::as_str).map(|s| s.trim_start_matches("minecraft:").to_string());
        let Some(kind) = kind.filter(|k| atomic_data::entity_id_by_name(k).is_some()) else {
            self.spawner_delay(g, dim, pos, cart, &e);
            return;
        };
        let mut nbt = entity.clone();
        nbt.remove("id");
        let fixed: Option<Vec<f64>> = match entity.get("Pos") {
            Some(Tag::List(l)) if l.len() == 3 => Some(l.iter().filter_map(Tag::as_f64).collect()),
            _ => None,
        };
        nbt.remove("Pos");
        let rules = data.get("custom_spawn_rules").and_then(Tag::as_compound);
        let mut spawned = false;
        for _ in 0..count {
            let w = g.world_for_mut(dim);
            let at = match &fixed {
                Some(v) if v.len() == 3 => [v[0], v[1], v[2]],
                _ => {
                    let mut off = || (w.rand_f64() - w.rand_f64()) * range + 0.5;
                    let (x, z) = (pos.x as f64 + off(), pos.z as f64 + off());
                    [x, (pos.y + w.rand_int(3) as i32 - 1) as f64, z]
                }
            };
            if !self.spawner_position(g, dim, &kind, at, rules) {
                continue;
            }
            let b = Aabb {
                min: [pos.x as f64 - range, pos.y as f64 - range, pos.z as f64 - range],
                max: [pos.x as f64 + 1.0 + range, pos.y as f64 + 1.0 + range, pos.z as f64 + 1.0 + range],
            };
            let id = atomic_data::entity_id_by_name(&kind).unwrap_or(0);
            let same = g.mobs.iter().filter(|m| m.dimension == dim && m.entity_type_id == id && m.health > 0.0).filter(|m| {
                let d = m.def();
                Aabb::of_entity(m.x, m.y, m.z, d.width as f64, d.height as f64).intersects(&b)
            });
            if same.count() >= most {
                self.spawner_delay(g, dim, pos, cart, &e);
                return;
            }
            if !self.may_spawn(g, &kind, dim, at, atomic_plugin_api::SpawnCause::Spawner) {
                spawned = true;
                continue;
            }
            let mobs = g.mobs.len();
            self.summon_entity(g, dim, &kind, (at[0], at[1], at[2]), &nbt);
            let yaw = g.world_for_mut(dim).rand_f32() * 360.0;
            if g.mobs.len() > mobs {
                let m = &mut g.mobs[mobs];
                m.yaw = yaw;
                let id = m.entity_id;
                g.level_event(dim, 2004, pos, 0, false, self.compression());
                g.to_watchers(id, encode_entity_event(id, 20, self.compression()));
            } else {
                g.level_event(dim, 2004, pos, 0, false, self.compression());
            }
            spawned = true;
        }
        if spawned {
            self.spawner_delay(g, dim, pos, cart, &e);
        }
    }

    /// `BaseSpawner.setEntityId`: a spawn egg was used on it.
    pub(crate) fn set_spawner(&self, g: &mut TenantInner, dim: Dimension, pos: BlockPos, kind: &str) {
        let e = g.block_entity_extra.get(&(dim, pos)).cloned().unwrap_or_default();
        let known = e.get("SpawnData").and_then(Tag::as_compound).cloned();
        let mut data = known.or_else(|| pick_potential(g, dim, &e)).unwrap_or_default();
        let mut entity = data.get("entity").and_then(Tag::as_compound).cloned().unwrap_or_default();
        entity.put("id", Tag::String(format!("minecraft:{kind}")));
        data.put("entity", Tag::Compound(entity));
        let x = g.block_entity_extra.entry((dim, pos)).or_default();
        x.put("SpawnData", Tag::Compound(data));
        // Otherwise the next round would bring the old mobs back.
        x.put("SpawnPotentials", Tag::List(Vec::new()));
        g.block_entities.entry((dim, pos)).or_insert(BlockEntityState::Generic);
        g.block_changed(dim, pos);
        g.survival_dirty = true;
    }

    /// `BaseSpawner.delay`
    fn spawner_delay(
        &self,
        g: &mut TenantInner,
        dim: Dimension,
        pos: BlockPos,
        cart: Option<i32>,
        e: &Compound,
    ) -> i32 {
        let num = |k: &str, d: f64| e.get(k).and_then(Tag::as_f64).unwrap_or(d) as i32;
        let (min, max) = (num("MinSpawnDelay", 200.0), num("MaxSpawnDelay", 800.0));
        let n = if max <= min { min } else { min + g.world_for_mut(dim).rand_int((max - min) as u32) as i32 };
        let next = pick_potential(g, dim, e);
        let x = spawner_mut(g, dim, pos, cart);
        x.put("Delay", Tag::Short(n as i16));
        if let Some(d) = next {
            x.put("SpawnData", Tag::Compound(d));
        }
        if let Some(id) = cart {
            g.to_watchers(id, encode_entity_event(id, 1, self.compression()));
            return n;
        }
        g.block_entities.entry((dim, pos)).or_insert(BlockEntityState::Generic);
        let b = atomic_data::state_to_block_id(g.world_for_mut(dim).get_block(pos));
        let interner = self.interner.clone();
        self.world_act(g, dim, &interner, |w, _| atomic_world::vredstone::block_event(w, pos, b, 1, 0));
        g.block_changed(dim, pos);
        n
    }

    /// Somebody comes to a chunk nobody was in yet: it gets its mobs, and its block entities start to work.
    pub(crate) fn first_visit(&self, g: &mut TenantInner, dim: Dimension, c: ChunkPos) {
        if g.populated.has(dim, c) {
            return;
        }
        self.populate_chunk(g, dim, c);
        // Otherwise a chunk next to it is missing, and this happens again soon.
        if g.populated.has(dim, c) {
            self.adopt_generated(g, dim, c);
        }
    }

    /// Spawners and hives that came with the terrain start to work when their chunk is first seen.
    pub(crate) fn adopt_generated(&self, g: &mut TenantInner, dim: Dimension, c: ChunkPos) {
        g.world_for_mut(dim).resume_from_file(c);
        let Some(w) = g.world_for(dim) else { return };
        let base = w.base(c);
        // Whatever comes from a file is real from the start: signs, chests with things in them.
        let all = w.source.in_map(c);
        let block = |st: u16| atomic_data::state_to_block_id(st);
        let was = |p: BlockPos| base.get((p.x & 15) as usize, (p.y - dim.min_y()) as usize, (p.z & 15) as usize);
        let found: Vec<(BlockPos, String)> = base
            .block_entities
            .iter()
            .filter(|b| all || ["mob_spawner", "beehive", "trial_spawner", "vault", "creaking_heart"].contains(&b.id.trim_start_matches("minecraft:")))
            // Not where something was put before anybody came.
            .filter(|b| !g.block_entities.contains_key(&(dim, b.pos)))
            .filter(|b| !all || b.pos.y >= dim.min_y() && block(w.get_block(b.pos)) == block(was(b.pos)))
            .filter(|b| all || matches!(state_name(w.get_block(b.pos)), "spawner" | "beehive" | "bee_nest" | "trial_spawner" | "vault" | "creaking_heart"))
            .map(|b| (b.pos, b.nbt.clone()))
            .collect();
        for (pos, nbt) in found {
            if let Ok(c) = super::nbt::parse_snbt_compound(&nbt) {
                self.set_block_entity(g, dim, pos, &c);
            }
        }
    }

    /// [`Self::first_visit`] of a chunk from a file that something is done to while nobody is there. What is in the file must not
    /// replace that later.
    pub(crate) fn visit_map(&self, g: &mut TenantInner, dim: Dimension, c: ChunkPos) {
        if g.world_for(dim).is_some_and(|w| w.source.in_map(c)) {
            self.first_visit(g, dim, c);
        }
    }

    /// [`Self::visit_map`] for all chunks of a box.
    pub(crate) fn visit_maps(&self, g: &mut TenantInner, dim: Dimension, a: BlockPos, b: BlockPos) {
        if !g.world_for(dim).is_some_and(|w| w.source.has_map()) {
            return;
        }
        for x in a.x.min(b.x) >> 4..=a.x.max(b.x) >> 4 {
            for z in a.z.min(b.z) >> 4..=a.z.max(b.z) >> 4 {
                self.visit_map(g, dim, ChunkPos::new(x, z));
            }
        }
    }
}

fn spawner_data(g: &TenantInner, dim: Dimension, pos: BlockPos, cart: Option<i32>) -> Compound {
    match cart {
        Some(id) => g.extras.get(&id).map(|c| (**c).clone()),
        None => g.block_entity_extra.get(&(dim, pos)).cloned(),
    }
    .unwrap_or_default()
}

fn spawner_mut(g: &mut TenantInner, dim: Dimension, pos: BlockPos, cart: Option<i32>) -> &mut Compound {
    match cart {
        Some(id) => g.extras.entry(id).or_default(),
        None => g.block_entity_extra.entry((dim, pos)).or_default(),
    }
}

/// `WeightedList.getRandom` of the `SpawnPotentials`.
fn pick_potential(g: &mut TenantInner, dim: Dimension, e: &Compound) -> Option<Compound> {
    let Some(Tag::List(l)) = e.get("SpawnPotentials") else { return None };
    let l: Vec<(&Compound, i32)> = l
        .iter()
        .filter_map(Tag::as_compound)
        .filter_map(|c| Some((c.get("data")?.as_compound()?, c.get("weight").and_then(Tag::as_f64).unwrap_or(1.0) as i32)))
        .collect();
    let total: i32 = l.iter().map(|e| e.1).sum();
    if total <= 0 {
        return None;
    }
    let mut k = g.world_for_mut(dim).rand_int(total as u32) as i32;
    l.into_iter()
        .find(|e| {
            k -= e.1;
            k < 0
        })
        .map(|e| e.0.clone())
}

/// `BeaconBlockEntity.updateBase`
pub fn base_levels(w: &atomic_world::overlay::TenantWorld, pos: BlockPos) -> u8 {
    let full = |k: i32| {
        pos.y - k >= w.dimension.min_y()
            && (-k..=k).all(|x| (-k..=k).all(|z| tagged(w.get_block(BlockPos::new(pos.x + x, pos.y - k, pos.z + z)), "beacon_base_blocks")))
    };
    (1..=4).take_while(|k| full(*k)).count() as u8
}

/// `ConduitBlockEntity.updateShape`: blocks of the frame, 0 without water around.
fn conduit_frame(w: &atomic_world::overlay::TenantWorld, pos: BlockPos) -> i32 {
    let at = |x: i32, y: i32, z: i32| w.get_block(BlockPos::new(pos.x + x, pos.y + y, pos.z + z));
    let ring = |r: i32| (-r..=r).flat_map(move |x| (-r..=r).flat_map(move |y| (-r..=r).map(move |z| (x, y, z))));
    if !ring(1).all(|(x, y, z)| blocks::is_water_or_waterlogged(at(x, y, z))) {
        return 0;
    }
    let mut n = 0;
    for (x, y, z) in ring(2) {
        let (a, b, c) = (x.abs(), y.abs(), z.abs());
        let frame = (a > 1 || b > 1 || c > 1)
            && (x == 0 && (b == 2 || c == 2) || y == 0 && (a == 2 || c == 2) || z == 0 && (a == 2 || b == 2));
        if frame && matches!(state_name(at(x, y, z)), "prismarine" | "prismarine_bricks" | "sea_lantern" | "dark_prismarine") {
            n += 1;
        }
    }
    n
}

/// `Vec3i.closerThan`: whether the block something is in is closer than `range`. The squares of far ones
/// do not fit into an i32.
fn closer(pos: BlockPos, at: [f64; 3], range: i32) -> bool {
    let d = [at[0].floor() as i64 - pos.x as i64, at[1].floor() as i64 - pos.y as i64, at[2].floor() as i64 - pos.z as i64];
    d.iter().map(|v| v * v).sum::<i64>() < range as i64 * range as i64
}

#[cfg(test)]
mod tests {
    use super::*;

    fn st(n: &str, c: u8) -> ItemStack {
        ItemStack::new(atomic_data::item_id_by_name(n).unwrap() as i32, c)
    }

    #[test]
    fn smelting_takes_ten_seconds_and_counts_recipes() {
        let mut f = FurnaceState::new_station(0);
        f.set_items(&[st("raw_iron", 2), st("lava_bucket", 1), ItemStack::EMPTY]);
        for _ in 0..200 {
            f.tick();
        }
        assert_eq!((f.output, f.input.count, name(&f.fuel)), (st("iron_ingot", 1), 1, "bucket"));
        assert_eq!(f.recipes.len(), 1);
    }

    #[test]
    fn gunpowder_makes_splash_potions() {
        let mut b = BrewingStandState::default();
        b.slots[0] = ItemStack::new_potion(st("potion", 1).item_id, 0);
        b.slots[3] = st("gunpowder", 1);
        b.slots[4] = st("blaze_powder", 1);
        for _ in 0..401 {
            b.tick();
        }
        assert_eq!((name(&b.slots[0]), b.fuel_charges), ("splash_potion", 19));
    }

    #[test]
    fn a_conduit_does_not_reach_far() {
        let pos = BlockPos::new(0, 60, 0);
        assert!(closer(pos, [95.5, 60.0, 0.5], 96) && !closer(pos, [96.5, 60.0, 0.5], 96));
        // Squared, these are negative or close to 0 in an i32.
        for x in [46_341.0, -60_000.0, 65_536.0, 29_999_983.0] {
            assert!(!closer(pos, [x, 60.0, 0.0], 96), "{x}");
        }
    }
}

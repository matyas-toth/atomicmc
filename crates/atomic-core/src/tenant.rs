//! Isolated per-tenant runtime state (only resident in RAM while tenant is HOT).
//!
//! Full vanilla 1.21.8 survival gameplay:
//! - Multi-dimension CoW worlds (Overworld + lazily allocated Nether & End)
//! - 46-slot player inventories, 2x2 & 3x3 crafting, chests, ticking furnaces
//! - Dropped item entities (`entity_type=69`) + auto-pickup & survival tool-tier loot
//! - Combat (weapon damage, crits, knockback, vanilla armor math, 10-tick i-frames, death/respawn)
//! - Survival vitals (health, hunger, saturation, regen, starvation, fall damage, drowning, lava/fire, food, XP)
//! - Goal-driven Mob AI (passive wander/panic, hostile chase/melee, Creeper fuse/explosion, daylight undead burn)
//! - Real fluids, redstone, pistons, TNT fuses, crops & Nether portals
//! - Exact per-subsystem nanosecond profiling counters
//!
//! When a tenant hibernates (0 players), this entire struct is flushed and dropped -> 0 B RAM, 0 CPU.

use crate::combat::{
    PlayerVitals,
};
use crate::inventory::PlayerInventory;
use crate::features::{Settled, terrain};
use crate::transfers::{Arrival, TransferRequest};
use crate::worlds::places::Landing;
use crate::vanilla::drops::Drop;
use crate::worlds::Worlds;
use crate::worlds::config::Spot;
use crate::mob_ai::{
    ArrowProjectile, DroppedItemEntity, MobExtra, PrimedTntEntity,
    ProjectileKind, VehicleEntity, VehicleKind, WorldMob,
};
use crate::layout::{Instance, Layout};
use crate::messages::{Message, shown};
use crate::permissions::{Place, SKIP_WHITELIST};
use crate::plugins::{Pace, Room, Sidebar, Watch, copies::Copies};
use crate::panel::{now_epoch, AccessLists, ConsoleLine, TenantSettings};
use crate::saver::{SaveJob, Saver};
use crate::survival_persist::{
    build_player_survival_record, hydrate_block_entities, SurvivalSnapshot,
    SavedPlayerSurvival, TenantSurvivalSave,
};
use atomic_plugin_api::TransferError;
use atomic_protocol::ids::damage_type_id;
use atomic_protocol::items::{self, ItemStack};
use atomic_protocol::shared::SharedProtocolAssets;
use atomic_protocol::text::Text;
use atomic_protocol::packets::*;
use atomic_world::sculk::Event;
use atomic_protocol::types::BlockPos;
use atomic_storage::{PersistedPlayerState, PersistedTenantMeta};
use atomic_world::blocks;
use atomic_world::source::{LevelType, WorldSource};
use crate::vanilla::blast::{Blast, Interaction};
use atomic_world::overlay::{
    encode_chunk_from_snapshot, ChunkSnapshot, SharedChunkWireCache, TenantWorld,
    WorldMutationEvents,
};
use atomic_world::section::SectionInterner;
use atomic_world::{ChunkPos, Dimension, DimensionKind, World};
use bytes::Bytes;
use parking_lot::{Mutex, RwLock};
use rayon::prelude::*;
use rustc_hash::{FxHashMap, FxHashSet};
use serde::Serialize;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Instant;
use uuid::Uuid;

/// `max-tnt-per-tick` of Spigot, for each dimension. The others wait where they are, with their fuse.
const MAX_TNT_TICKS: u32 = 100;

#[derive(Debug, Default, Clone, Copy, Serialize)]
pub struct SubsystemTimings {
    pub fluids_ns: u64,
    pub redstone_ns: u64,
    pub furnaces_ns: u64,
    pub vitals_ns: u64,
    pub mob_ai_ns: u64,
    pub items_ns: u64,
    pub lock_wait_ns: u64,
    pub chunk_prepare_ns: u64,
    pub environment_ns: u64,
    pub save_snapshot_ns: u64,
    pub chunk_snapshot_ns: u64,
    pub chunk_encode_ns: u64,
    pub chunk_enqueue_ns: u64,
    pub env_weather_ns: u64,
    pub env_scheduled_ns: u64,
    pub env_random_ns: u64,
    pub env_sky_ns: u64,
    pub env_flush_ns: u64,
    pub env_border_ns: u64,
    pub env_spawning_ns: u64,
    pub env_visitors_ns: u64,
    pub env_raids_ns: u64,
    pub env_fight_ns: u64,
    pub env_campfires_ns: u64,
    pub env_effects_ns: u64,
    pub plugins_ns: u64,
    pub tracking_ns: u64,
    pub tnt_ns: u64,
}

fn profile_elapsed(start: Option<Instant>) -> u64 {
    start.map_or(0, |t| t.elapsed().as_nanos() as u64)
}

pub struct TenantTickResult {
    pub should_hibernate: bool,
    pub dirty_deltas: Vec<(BlockPos, u16)>,
    pub dirty_sections: Vec<(ChunkPos, u8, atomic_world::overlay::Patch)>,
    pub meta_snapshot: Option<PersistedTenantMeta>,
    /// Settings, access lists and default game mode to save after a command changed them.
    pub access: Option<(TenantSettings, AccessLists, u8)>,
    pub timings: SubsystemTimings,
}

/// The place of an Instance in its Network.
pub struct Home {
    pub layout: Arc<Layout>,
    /// Its configuration, which outlives the one of the Network if the Instance is removed from that.
    pub(crate) instance: RwLock<Arc<Instance>>,
    pub room: Arc<Room>,
    pub pace: Pace,
    pub(crate) paces: crate::stats::Paces,
    pub watch: Watch,
    /// The configuration does not have it any more. Its players go to the entry Service, and then it falls asleep.
    pub(crate) closing: AtomicBool,
    /// Nothing of it is saved any more.
    pub(crate) discard: AtomicBool,
    /// What to do once it sleeps, if that is for good.
    pub(crate) after: Mutex<Option<Box<dyn FnOnce() + Send>>>,
}

impl Home {
    pub(crate) fn new(layout: Arc<Layout>, instance: Arc<Instance>, place: Arc<Place>) -> Self {
        let (instance, room) = (RwLock::new(instance), Room::new(place));
        let (closing, discard) = (AtomicBool::new(false), AtomicBool::new(false));
        Self { layout, instance, room, pace: Pace::default(), paces: Default::default(), watch: Watch::default(), closing, discard, after: Mutex::default() }
    }

    pub fn place(&self) -> Arc<Place> {
        self.room.place()
    }

    pub(crate) fn instance(&self) -> Arc<Instance> {
        self.instance.read().clone()
    }
}

/// Asks the connection of a player for transfers.
#[derive(Clone)]
pub struct Control {
    pub requests: tokio::sync::mpsc::UnboundedSender<TransferRequest>,
    /// One is under way.
    pub busy: Arc<AtomicBool>,
    /// The connection itself, in all Instances.
    pub session: Arc<crate::conn::LiveSession>,
}

pub struct ConnectedPlayer {
    pub entity_id: i32,
    pub uuid: Uuid,
    pub username: String,
    /// There is none without a Network.
    pub control: Option<Control>,
    /// Where the player goes, once the connection takes them out of this Instance.
    pub leaves_to: Option<String>,
    /// The sidebar of a plugin.
    pub sidebar: Option<Box<Sidebar>>,
    /// Bars of plugins, and the dialog one has asked something with.
    pub plugin_bars: Vec<crate::plugins::window::Bar>,
    pub asked: Option<crate::plugins::window::Asked>,
    /// What the client knows about the space above and below the list of players.
    pub tab: Option<Box<[String; 2]>>,
    pub compression: Option<usize>,
    pub dimension: Dimension,
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub yaw: f32,
    pub pitch: f32,
    pub on_ground: bool,
    pub held_slot: u8,
    pub gamemode: u8,
    /// How the locator bar shows this player, if a command changed that.
    pub locator: Option<Box<crate::vanilla::waypoints::Icon>>,
    /// Entity a spectator looks through.
    pub camera: Option<i32>,
    pub view_distance: i32,
    /// What the client asked for.
    pub wanted_view: i32,
    pub center_chunk: ChunkPos,
    pub loaded_chunks: FxHashSet<ChunkPos>,
    pub inventory: PlayerInventory,
    pub vitals: PlayerVitals,
    /// The open screen besides the player's own inventory.
    pub menu: Option<Box<crate::vanilla::menus::Menu>>,
    /// `InventoryMenu`
    pub own: Box<crate::vanilla::menus::Menu>,
    pub next_window_id: i32,
    pub portal_cooldown: u16,
    /// `nextChatIndex`
    pub chat_index: i32,
    /// `lastActionTime`
    pub last_action: Instant,
    /// `wonGame`: watching the end credits.
    pub won: bool,
    /// -1 until the game mode first changes.
    pub prev_gamemode: i8,
    pub flying: bool,
    pub client: crate::vanilla::player_sync::ClientInfo,
    /// What others see, such as the skin.
    pub properties: ProfileProperties,
    /// What came with the login, whatever the player wears now.
    pub profile: ProfileProperties,
    pub sent: crate::vanilla::player_sync::PlayerSent,
    /// Entities the client knows, sorted by id.
    pub tracked: Vec<i32>,
    pub ping: crate::vanilla::player_sync::Ping,
    pub moves: crate::vanilla::player_move::Moves,
    pub pending: crate::vanilla::player_sync::Pending,
    pub editing_sign: Option<(Dimension, BlockPos)>,
    /// `CombatTracker` entries of the current fight.
    pub combat: Vec<crate::vanilla::death::CombatEntry>,
    pub last_death: Option<(Dimension, BlockPos)>,
    pub shoulders: Option<Box<crate::vanilla::shoulders::Shoulders>>,
    pub respawn: Option<crate::vanilla::respawn::RespawnConfig>,
    /// `raidOmenPosition`
    pub omen_at: Option<BlockPos>,
    /// How often shriekers have warned of this player.
    pub warned: crate::vanilla::sculk::Warned,
    pub sleep: crate::vanilla::respawn::Sleep,
    /// `lastHurtByMob` and `lastHurtMob` with their times.
    pub tags: Vec<String>,
    pub last_hurt_by: Option<(i32, u64)>,
    pub last_hurt_mob: Option<(i32, u64)>,
    /// Ticks left until a silent client counts as loaded (`clientLoadedTimeoutTimer`, 0 = loaded).
    pub client_wait: u8,
    /// When `attackStrengthTicker` was reset: with a swing or another item in the hand.
    pub last_attack_tick: u64,
    /// When this player last wrote into a book.
    pub last_book: Option<Instant>,
    pub last_main: i32,
    pub adv: Box<crate::vanilla::advancements::Progress>,
    /// Speed the server believes this body has from being pushed; the client moves it.
    pub pushed: [f64; 2],
    /// The movement keys held, as the client last told (`lastClientInput`).
    pub input: u8,
    /// Velocity from being hit that the client still has to hear about.
    pub shoved: Option<[f64; 3]>,
    /// A plugin keeps them where they are.
    pub rooted: bool,
    /// The client takes no messages from players, see [`LoginInfo::secure_chat`].
    pub secure_chat: bool,
    /// `Entity.hurtMarked`
    pub hurt_marked: bool,
    /// The speed others were last told.
    pub told_speed: [f64; 3],
    /// Bosses whose bar is on the screen.
    pub bars: Vec<(i32, Uuid)>,
    /// `ServerPlayerGameMode` digging state (Paper lag-compensated ticks).
    pub dig: DigState,
    pub riding_vehicle: Option<i32>,
    pub is_gliding: bool,
    /// `fallFlyTicks`
    pub glided: u32,
    pub use_item_start_tick: Option<u64>,
    /// Hand of the item being used (0 main, 1 off).
    pub use_hand: u8,
    /// Item being used (a different item in that hand cancels the use).
    pub use_item_id: i32,
    /// `ItemCooldowns`: (item id, game time the cooldown ends).
    pub item_cooldowns: Vec<(String, u64)>,
    pub pose: u8,
    pub enchant_seed: i32,
    /// Sparse vanilla attribute overrides (base/modifiers); empty = type defaults.
    pub attributes: Vec<crate::vanilla::attributes::AttrOverride>,
    /// Client-side view of the open block-entity menu (vanilla remote slots/data).
    /// Vanilla `PlayerChunkSender` pacing for chunks streamed after join.
    pub chunk_sender: ChunkSender,
    /// NPCs and holograms the client knows.
    pub scene: crate::scene::Viewer,
    pub tx: crate::net::PacketTx,
}

/// `ServerPlayerGameMode` block-breaking state. Paper measures dig time in lag-compensated
/// ticks (`(nanoTime - serverInit) / 50ms`), so a stopped dig keeps progressing in real time.
#[derive(Debug, Default, Clone, Copy)]
pub struct DigState {
    /// `isDestroyingBlock` at `destroyPos` since `destroyProgressStart`.
    pub destroying: Option<(BlockPos, i64)>,
    /// `hasDelayedDestroy` at `delayedDestroyPos` since `delayedTickStart`.
    pub delayed: Option<(BlockPos, i64)>,
    pub last_sent: i32,
}

/// Paper `Level.getLagCompensationTick()`: wall-clock ticks since server start.
pub fn lag_compensation_tick() -> i64 {
    static INIT: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    let init = INIT.get_or_init(std::time::Instant::now);
    (init.elapsed().as_nanos() / 50_000_000) as i64
}

/// Vanilla `PlayerChunkSender`: chunks wait in `pending` and go out nearest-first in batches
/// sized by the client's acknowledged rate, so gameplay packets are never stuck behind a
/// whole view-distance ring of chunk data.
pub struct ChunkSender {
    /// Chunks in view whose terrain is still being generated.
    pub waiting: Vec<ChunkPos>,
    pub pending: Vec<ChunkPos>,
    /// Invalidates batches prepared before a respawn or dimension transition.
    pub epoch: u64,
    pub desired_per_tick: f32,
    pub quota: f32,
    pub unacked: i32,
    pub max_unacked: i32,
}

impl Default for ChunkSender {
    fn default() -> Self {
        ChunkSender { waiting: Vec::new(), pending: Vec::new(), epoch: 0, desired_per_tick: 9.0, quota: 0.0, unacked: 0, max_unacked: 1 }
    }
}

/// Ask for the chunks right behind a view, as Paper does. Mobs and plants at its edge look at them
/// sooner or later. Alone each takes as much work as dozens of chunks take while the terrain they
/// have in common is there.
fn ask_around(center: ChunkPos, r: i32, w: &TenantWorld) {
    for i in -r..=r {
        for (x, z) in [(i, -r), (i, r), (-r, i), (r, i)] {
            w.source.request(ChunkPos::new(center.x + x, center.z + z));
        }
    }
}

/// Chunks one player may have queued on the generation pool at once.
const MAX_GENERATING: usize = 48;

impl ChunkSender {
    /// Move finished chunks from `waiting` to `pending`, requesting the nearest missing ones.
    /// `may` says which chunks this player gets to see.
    pub fn poll_generation(&mut self, center: ChunkPos, view: i32, w: &mut TenantWorld, may: impl Fn(ChunkPos) -> bool) {
        if self.waiting.is_empty() {
            return;
        }
        let d2 = |c: &ChunkPos| {
            let (dx, dz) = ((c.x - center.x) as i64, (c.z - center.z) as i64);
            dx * dx + dz * dz
        };
        self.waiting.sort_unstable_by_key(d2);
        let mut busy = 0;
        let mut i = 0;
        while i < self.waiting.len() && busy < MAX_GENERATING {
            let c = self.waiting[i];
            if !may(c) {
                i += 1;
                continue;
            }
            let ready = w.pinned.contains_key(&c)
                || match w.source.request(c) {
                    Some(base) => {
                        w.pinned.insert(c, base);
                        true
                    }
                    None => false,
                };
            if ready {
                self.pending.push(c);
                self.waiting.remove(i);
            } else {
                busy += 1;
                i += 1;
            }
        }
        if self.waiting.is_empty() {
            ask_around(center, view + 1, w);
        }
    }

    /// Stop sending a chunk; false when the client already has it.
    pub fn drop_chunk(&mut self, c: ChunkPos) -> bool {
        for list in [&mut self.waiting, &mut self.pending] {
            if let Some(i) = list.iter().position(|x| *x == c) {
                list.swap_remove(i);
                return true;
            }
        }
        false
    }

    /// `sendNextChunks`: the chunks to send this tick (nearest first), if any.
    pub fn next_batch(&mut self, center: ChunkPos) -> Option<Vec<ChunkPos>> {
        if self.unacked >= self.max_unacked {
            return None;
        }
        let max = self.desired_per_tick.max(1.0);
        self.quota = (self.quota + self.desired_per_tick).min(max);
        if self.quota < 1.0 || self.pending.is_empty() {
            return None;
        }
        let n = (self.quota.floor() as usize).min(self.pending.len());
        let d2 = |c: &ChunkPos| {
            let (dx, dz) = ((c.x - center.x) as i64, (c.z - center.z) as i64);
            dx * dx + dz * dz
        };
        if n < self.pending.len() {
            self.pending.select_nth_unstable_by_key(n, d2);
        }
        let mut batch: Vec<ChunkPos> = self.pending.drain(..n).collect();
        batch.sort_by_key(d2);
        self.quota -= batch.len() as f32;
        Some(batch)
    }

    /// `onChunkBatchReceivedByClient`
    pub fn on_batch_received(&mut self, desired: f32) {
        self.unacked = (self.unacked - 1).max(0);
        self.desired_per_tick = if desired.is_nan() { 0.01 } else { desired.clamp(0.01, 64.0) };
        if self.unacked == 0 {
            self.quota = 1.0;
        }
        self.max_unacked = 10;
    }
}

impl ConnectedPlayer {
    pub(crate) fn request_transfer(&self, request: TransferRequest) {
        let refused = match &self.control {
            None => Some(TransferError::Unavailable),
            Some(c) if c.busy.swap(true, Ordering::AcqRel) => Some(TransferError::Busy),
            Some(c) => match c.requests.send(request) {
                Ok(()) => return,
                Err(e) => return request_refused(self, e.0, TransferError::PlayerLeft),
            },
        };
        if let Some(why) = refused {
            request_refused(self, request, why);
        }
    }
}

fn request_refused(p: &ConnectedPlayer, mut request: TransferRequest, why: TransferError) {
    match request.answer.take() {
        Some(answer) => answer.send(Err(why)),
        None => {
            let text = shown("instance", &Message::from(why.to_string()).error());
            let _ = p.tx.try_send(encode_system_chat_text(&text, false, p.compression));
        }
    }
}

pub struct TenantInner {
    pub meta: PersistedTenantMeta,
    pub settings: TenantSettings,
    pub access: AccessLists,
    /// Worlds that are found by hostname have none.
    pub(crate) home: Option<Arc<Home>>,
    pub(crate) plugins: Option<Box<Copies>>,
    pub(crate) edits: Box<crate::edits::Edits>,
    pub worlds: Worlds,
    pub block_entities: crate::vanilla::block_entities::BlockEntities,
    pub players: FxHashMap<i32, ConnectedPlayer>,
    pub offline_players: FxHashMap<Uuid, PersistedPlayerState>,
    pub offline_survival: FxHashMap<Uuid, Arc<SavedPlayerSurvival>>,
    pub mobs: Vec<WorldMob>,
    /// Who is where, while mobs tick.
    pub(crate) near: Option<crate::mob::near::Near>,
    pub vehicles: Vec<VehicleEntity>,
    pub dropped_items: Vec<DroppedItemEntity>,
    pub primed_tnts: Vec<PrimedTntEntity>,
    pub xp_orbs: Vec<crate::mob_ai::ExperienceOrbEntity>,
    pub falling_blocks: Vec<crate::mob_ai::FallingBlockEntity>,
    /// Bells that rang not long ago.
    pub bells: Vec<crate::vanilla::bells::Bell>,
    /// Weather (`rainLevel`/`thunderLevel` targets set by `/weather`).
    pub first_raining: bool,
    pub first_thundering: bool,
    /// `/setworldspawn` in the first World; the generated spawn otherwise.
    pub world_spawn: Option<(i32, i32, i32, f32)>,
    pub first_sleep: crate::vanilla::respawn::SleepStatus,
    /// Delayed destroys completed during the tick, broken once the lock is released.
    pub pending_player_breaks: Vec<(i32, BlockPos)>,
    pub arrows: Vec<ArrowProjectile>,
    /// Whom clouds leave alone for how long, by cloud.
    pub cloud_victims: rustc_hash::FxHashMap<i32, Vec<(i32, i32)>>,
    /// When phantoms, patrols, cats and traders come next.
    pub first_visits: crate::mob::wanderers::Visits,
    pub console_logs: VecDeque<ConsoleLine>,
    pub empty_since_tick: Option<u64>,
    pub last_flush_tick: u64,
    /// The last save had something that was going on, see [`Self::is_running`].
    pub saved_running: bool,
    pub survival_dirty: bool,
    /// Tenant-scoped vanilla tick rate / freeze / step / sprint state (`/tick`).
    pub tick_rate: crate::vanilla::tick_rate::TickRateState,
    /// Game rules of the Instance (`/gamerule`). A World can have some of its own, see [`TenantInner::rules`].
    pub gamerules: crate::vanilla::gamerules::GameRules,
    /// `/execute` source override for the command currently executing (vanilla `CommandSourceStack`).
    pub exec_source: Option<crate::vanilla::args::Source>,
    /// The command block whose command is running.
    pub speaker: Option<crate::vanilla::command_blocks::Speaker>,
    /// A forked `/execute` runs: failures stay unsaid.
    pub quiet: bool,
    /// What the command that just ran came to: whether it succeeded, and its number.
    pub outcome: (bool, i32),
    /// The functions that the command which is running has called.
    pub(crate) flow: crate::vanilla::functions::Flow,
    /// Functions of the data packs that are on.
    pub packs: crate::vanilla::datapacks::Packs,
    /// They are new: `#minecraft:load` runs with the next tick.
    pub packs_new: bool,
    /// Which of those that were read are in use.
    pub(crate) packs_taken: u64,
    /// Id of the entity that came into the world last.
    pub last_entity: i32,
    /// `ServerLevel.noSave`, until the world sleeps.
    pub no_save: bool,
    /// What keeps chunks going without a player near.
    pub tickets: crate::vanilla::block_entities::Tickets,
    pub naps: crate::mob::Naps,
    /// Chunks whose animals wait for the terrain next to them.
    pub unpopulated: Vec<(Dimension, ChunkPos)>,
    /// Chunks that something was teleported to, and until when they stay loaded.
    pub arrivals: Vec<(Dimension, ChunkPos, i64)>,
    /// Entities being read back are not shown to anybody.
    pub unseen: bool,
    /// The number of the command that is about to report success, unless it is one.
    pub result: Option<i32>,
    /// Cross-dimension player teleports requested by commands; applied after the lock is released.
    pub pending_dim_teleports: Vec<(i32, Dimension, (f64, f64, f64), (f32, f32))>,
    /// Look targets that belong after a deferred cross-dimension teleport.
    pub pending_dim_looks: Vec<(i32, bool, (f64, f64, f64), Option<(i32, bool)>)>,
    /// Vanilla scoreboard (empty = no heap).
    pub scoreboard: crate::vanilla::scoreboard::Scoreboard,
    /// Teams, boss bars, world border and force loaded chunks.
    pub state: Box<crate::vanilla::server_state::ServerState>,
    /// Settings or access lists changed by a command.
    pub access_dirty: bool,
    /// Vanilla block-entity NBT AtomicMC has no dedicated field for (custom names, locks).
    pub block_entity_extra: FxHashMap<(Dimension, BlockPos), crate::vanilla::nbt::Compound>,
    /// Campfires holding food (the only ones that tick).
    pub campfires: FxHashSet<(Dimension, BlockPos)>,
    /// Entities of types without a dedicated simulation (see [`crate::mob_ai::GenericEntity`]).
    pub generic_entities: Vec<crate::mob_ai::GenericEntity>,
    /// NBT of vehicles, items and projectiles that no field of theirs holds.
    pub extras: FxHashMap<i32, Box<crate::vanilla::nbt::Compound>>,
    /// Who is on whose lead.
    pub leashes: crate::vanilla::leash::Leashes,
    /// Chunks whose first animals and structure mobs have been placed.
    pub populated: crate::mob::spawner::Populated,
    pub dying: Vec<crate::mob::life::Dying>,
    /// Mobs without health that somebody still works with, and whose doing it is.
    pub doomed: Vec<(i32, Option<i32>)>,
    /// Block changes not sent yet.
    pub changed: crate::vanilla::block_sync::Changed,
    pub waypoints: Vec<crate::vanilla::waypoints::Waypoint>,
    pub tracked: FxHashMap<i32, crate::vanilla::tracker::Tracked>,
    /// Bobbers of fishing rods.
    pub hooks: Vec<crate::vanilla::fishing::Hook>,
    /// Who is on the way to another dimension.
    pub portals: crate::vanilla::portals::Portals,
    pub riding: crate::vanilla::riding::Riding,
    /// Positions of the players when their waypoints were last checked.
    pub waypoint_ends: Vec<(i32, ([u64; 3], bool, Dimension))>,
    pub sculk: Box<crate::vanilla::sculk::Sculk>,
    /// What pistons moved lately.
    pub piston_moved: Vec<crate::vanilla::pistons::Moved>,
    /// `getInhabitedTime` of chunks with players around.
    pub inhabited: FxHashMap<(Dimension, atomic_world::ChunkPos), u32>,
    /// NPCs and holograms.
    pub scene: crate::scene::Scene,
    /// Worlds beside the first one in which commands found entities since the last save.
    pub(crate) selected: Mutex<Vec<World>>,
}

/// Whether `pos` is at most `radius` blocks from `mid` along both axes, at any height.
fn in_square(mid: BlockPos, pos: BlockPos, radius: u16) -> bool {
    mid.x.abs_diff(pos.x).max(mid.z.abs_diff(pos.z)) <= radius as u32
}

impl TenantInner {
    /// For worlds without ranks: whether somebody is on their list of operators, or there is no list.
    pub fn is_op(&self, name: &str) -> bool {
        self.everybody_is_op() || self.access.ops.iter().any(|o| o.name.eq_ignore_ascii_case(name))
    }

    /// `ServerLevel.mayInteract`: whether a player may touch the block there, which nobody may beyond
    /// the world border, and not everybody near the spawn.
    pub(crate) fn may_interact(&self, eid: i32, dim: Dimension, pos: BlockPos) -> bool {
        self.in_border(dim, pos) && !self.under_spawn_protection(eid, dim, pos)
    }

    /// `DedicatedServer.isUnderSpawnProtection`: only the Overworld is, that of the first World. Without ranks, there have to be
    /// operators as well.
    fn under_spawn_protection(&self, eid: i32, dim: Dimension, pos: BlockPos) -> bool {
        let radius = self.settings.spawn_protection;
        radius > 0
            && dim == Dimension::OVERWORLD
            && in_square(self.spawn_point(dim), pos, radius)
            && self.players.contains_key(&eid)
            && !self.allows(eid, crate::permissions::GAME_MASTER)
    }

    fn take_access(&mut self) -> Option<(TenantSettings, AccessLists, u8)> {
        std::mem::take(&mut self.access_dirty).then(|| (self.settings.clone(), self.access.clone(), self.meta.gamemode))
    }

    pub(crate) fn everybody_is_op(&self) -> bool {
        self.home.is_none() && self.access.ops.is_empty()
    }

    pub(crate) fn check_join(
        &self,
        uuid: Uuid,
        name: &str,
        address: Option<std::net::IpAddr>,
    ) -> Result<(), (TransferError, &'static str)> {
        if self.players.len() >= self.meta.max_players as usize {
            return Err((TransferError::Full, "Server is full"));
        }
        if self.access.banned.iter().any(|b| b.name.eq_ignore_ascii_case(name)) {
            return Err((TransferError::Banned, "You are banned from this server"));
        }
        if address.is_some_and(|a| self.access.banned_ips.iter().any(|b| b.name == a.to_string())) {
            return Err((TransferError::Banned, "Your IP address is banned from this server"));
        }
        if self.settings.whitelist_enabled {
            let listed = self.access.whitelist.iter().any(|w| w.name.eq_ignore_ascii_case(name))
                || match &self.home {
                    Some(home) => home.layout.permissions.has(uuid, SKIP_WHITELIST, Some(&home.place())),
                    None => self.access.ops.iter().any(|o| o.name.eq_ignore_ascii_case(name)),
                };
            if !listed {
                return Err((TransferError::NotWhitelisted, "You are not whitelisted on this server"));
            }
        }
        Ok(())
    }

    pub fn push_log(&mut self, level: &str, text: impl Into<String>) {
        if self.console_logs.len() >= 250 {
            self.console_logs.pop_front();
        }
        self.console_logs.push_back(ConsoleLine {
            ts: now_epoch(),
            level: level.to_string(),
            text: text.into(),
        });
    }

    #[inline]
    pub fn world_for(&self, dim: Dimension) -> Option<&TenantWorld> {
        self.worlds.get(dim)
    }

    /// The shared generated world of a dimension.
    pub fn source_for(&self, dim: Dimension) -> Arc<WorldSource> {
        self.worlds.source(dim)
    }

    /// Unpin chunks no player of a dimension sees any more.
    pub fn unpin_unseen(&mut self) {
        let TenantInner { players, worlds, .. } = self;
        for w in worlds.all_mut() {
            let dim = w.dimension;
            w.pinned.retain(|c, _| w.running.get(c) == Some(&true) || players.values().any(|p| p.dimension == dim && p.loaded_chunks.contains(c)));
            w.forget_light();
            if w.pinned.is_empty() {
                w.pinned.shrink_to_fit();
            }
        }
    }

    #[inline]
    pub fn world_for_mut(&mut self, dim: Dimension) -> &mut TenantWorld {
        self.worlds.get_mut(dim)
    }

    /// Split borrow: dropped items (mutable) + a world (shared) for physics.
    pub fn dropped_items_and_world(&mut self, dim: Dimension) -> (&mut Vec<DroppedItemEntity>, &TenantWorld) {
        (&mut self.dropped_items, self.worlds.get(dim).unwrap_or(&self.worlds.first))
    }

    /// `Level.playSound(except, x, y, z, sound, source, volume, pitch)`: heard within
    /// `volume > 1 ? 16 * volume : 16` blocks.
    #[allow(clippy::too_many_arguments)]
    pub fn play_sound(
        &self,
        dim: Dimension,
        at: (f64, f64, f64),
        name: &str,
        source: i32,
        volume: f32,
        pitch: f32,
        except: Option<i32>,
        comp: Option<usize>,
    ) {
        let Some(id) = atomic_data::sound_event_id(name) else { return };
        let range = if volume > 1.0 { 16.0 * volume as f64 } else { 16.0 };
        let mut pkt: Option<Bytes> = None;
        for p in self.players.values() {
            let d2 = (p.x - at.0).powi(2) + (p.y - at.1).powi(2) + (p.z - at.2).powi(2);
            if p.dimension != dim || Some(p.entity_id) == except || d2 >= range * range {
                continue;
            }
            let seed = self.meta.world_age;
            let b = pkt.get_or_insert_with(|| encode_sound(id, source, at, volume, pitch, seed, comp));
            let _ = p.tx.try_send(b.clone());
        }
    }

    /// `Level.playSound(null, entity, ...)`: a sound that stays with an entity.
    pub fn play_sound_of(&self, eid: i32, dim: Dimension, at: (f64, f64, f64), name: &str, source: i32, volume: f32, pitch: f32, comp: Option<usize>) {
        let Some(id) = atomic_data::sound_event_id(name) else { return };
        let range = if volume > 1.0 { 16.0 * volume as f64 } else { 16.0 };
        for p in self.players.values().filter(|p| p.dimension == dim) {
            if (p.x - at.0).powi(2) + (p.y - at.1).powi(2) + (p.z - at.2).powi(2) < range * range {
                let _ = p.tx.try_send(encode_sound_entity(id, source, eid, volume, pitch, self.meta.world_age, comp));
            }
        }
    }

    pub fn broadcast_dim(&self, dim: Dimension, pkt: Bytes) {
        for p in self.players.values() {
            if p.dimension == dim {
                let _ = p.tx.try_send(pkt.clone());
            }
        }
    }

    /// Copies what has to be saved. The world is locked meanwhile, so whatever can wait is left to
    /// [`SurvivalSnapshot::into_save`].
    pub fn survival_snapshot(&mut self) -> SurvivalSnapshot {
        self.snapshot(false)
    }

    /// The `regular` ones, every few seconds, leave out Worlds that are saved already as they are.
    fn snapshot(&mut self, regular: bool) -> SurvivalSnapshot {
        let views = self.entity_views();
        let resting = self.resting_worlds(&views, regular);
        let wanted = |w: World| !resting.contains(&w);
        let online: FxHashSet<Uuid> = self.players.values().map(|p| p.uuid).collect();
        let offline = self.offline_survival.iter().filter(|(uuid, _)| !online.contains(*uuid)).map(|(_, p)| Arc::clone(p));
        let players = offline
            .chain(self.players.values().map(|p| {
                Arc::new(build_player_survival_record(p.uuid, p.dimension, &p.vitals, &p.inventory, &p.attributes, p.respawn, &p.tags, &p.adv, p.warned, p.shoulders.as_deref(), p.flying))
            }))
            .collect();
        let mut sections = Vec::new();
        let mut old = |w: Option<&TenantWorld>| {
            let all = crate::worlds::save::Changes::of(w);
            if let Some(w) = w.filter(|_| !all.sections.is_empty()) {
                sections.push((w.dimension.kind as u8, all.sections));
            }
            all.blocks.into_iter().map(|(p, st)| (p.x, p.y, p.z, st)).collect()
        };
        let (nether_deltas, end_deltas) = (old(self.worlds.nether.as_deref()), old(self.worlds.end.as_deref()));
        let mut entities = crate::vanilla::persist::snapshot_entities(self, views, wanted);
        let more = self.home.as_ref().map(|home| home.instance().more_worlds.clone());
        let more_worlds = more.map_or_else(Vec::new, |folder| self.world_snapshots(&folder, &mut entities, &resting));
        SurvivalSnapshot {
            players,
            block_entities: self.block_entities.snapshot(wanted),
            entities: entities.into_iter().map(|e| e.1).collect(),
            more_worlds,
            sections,
            block_entity_extra: self.block_entity_extra.iter().filter(|(k, _)| wanted(k.0.world)).map(|(&k, c)| (k, c.clone())).collect(),
            rest: TenantSurvivalSave {
                nether_deltas,
                end_deltas,
                gamerules: self.gamerules.non_default(),
                world_spawn: self.world_spawn,
                populated: self.populated.save(World::FIRST),
                land: self.worlds.settled.as_ref().map(Settled::rows),
                sequences: self.worlds.first.loot.save(),
                state: {
                    let mut s = self.state.clone();
                    s.board = self.scoreboard.clone();
                    (!s.is_empty()).then_some(s)
                },
                rests: self.scene.save_rests(),
                running: self.running(World::FIRST),
                ..Default::default()
            },
        }
    }
}

pub struct TenantRuntime {
    pub tenant_hash: u64,
    pub host: String,
    pub compression: Option<usize>,
    pub next_entity_id: AtomicI32,
    pub online_count: AtomicU32,
    pub last_active_tick: AtomicU64,
    pub pinned_hot: AtomicBool,
    /// Connections on their way in; the world stays awake for them.
    pub joining: std::sync::atomic::AtomicUsize,
    /// Lock-free mirror of the tenant's vanilla game time (`meta.world_age`), the clock used to
    /// schedule block ticks from packet/command handlers.
    pub game_time: AtomicU64,
    /// Process-wide shared section interner (immutable chunk section storage).
    pub interner: Arc<SectionInterner>,
    pub assets: Arc<SharedProtocolAssets>,
    pub(crate) home: Option<Arc<Home>>,
    /// Where the survival state goes. An Instance of a Network has its folder in its configuration.
    pub(crate) saver: (Arc<Saver>, PathBuf),
    /// Data packs that were read while the game went on.
    pub(crate) packs_ready: Arc<crate::vanilla::datapacks::Ready>,
    pub inner: Mutex<TenantInner>,
}

#[derive(Debug, Clone, Serialize)]
pub struct PlayerSnapshot {
    pub entity_id: i32,
    pub uuid: String,
    pub username: String,
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub gamemode: u8,
    pub held_slot: u8,
}

#[derive(Debug, Clone, Serialize)]
pub struct TenantSummary {
    pub host: String,
    pub state: &'static str,
    pub pinned_hot: bool,
    pub seed: String,
    pub gamemode: u8,
    pub max_players: u16,
    pub online_players: usize,
    pub world_age: i64,
    pub time_of_day: i64,
    pub motd: String,
    pub modified_chunks: usize,
    pub total_mutations: u64,
    pub est_ram_bytes: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct TenantDetail {
    pub summary: TenantSummary,
    pub players: Vec<PlayerSnapshot>,
    pub offline_players_count: usize,
    pub mobs_count: usize,
    pub scheduled_ticks: usize,
}

pub struct PlayerJoinPlan {
    pub entity_id: i32,
    pub source: Arc<WorldSource>,
    pub dimension: Dimension,
    pub header_packets: Vec<Bytes>,
    pub spawn_sync_packet: Bytes,
    /// Block entity data of the core chunks.
    pub after_chunks: Vec<Bytes>,
    pub core_chunks: Vec<(ChunkPos, ChunkSnapshot)>,
}

impl TenantRuntime {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        tenant_hash: u64,
        meta: PersistedTenantMeta,
        settings: TenantSettings,
        access: AccessLists,
        home: Option<Arc<Home>>,
        deltas: &[(BlockPos, u16)],
        sections: &[(usize, Vec<u8>)],
        offline_players: FxHashMap<Uuid, PersistedPlayerState>,
        mut survival_save: Option<TenantSurvivalSave>,
        compression: Option<usize>,
        current_tick: u64,
        spawn_ambient_mobs: bool,
        interner: Arc<SectionInterner>,
        assets: Arc<SharedProtocolAssets>,
        saver: (Arc<Saver>, PathBuf),
    ) -> Arc<Self> {
        let level = LevelType::from_u8(meta.level_type);
        let sections: Vec<_> = sections.iter().map(|(older, bytes)| (*older, atomic_world::bulk::decode_sections(bytes))).collect();
        let settled = (!settings.features.world_generation).then(|| {
            let of = |kind, blocks: &mut dyn Iterator<Item = (i32, i32)>| blocks.map(|(x, z)| (kind, ChunkPos::from_block(x, z))).collect::<Vec<_>>();
            let mut changed = of(DimensionKind::Overworld, &mut deltas.iter().map(|(p, _)| (p.x, p.z)));
            changed.extend(sections.iter().flat_map(|s| &s.1).flatten().map(|s| (DimensionKind::Overworld, s.0)));
            let sv = survival_save.as_ref();
            changed.extend(sv.map_or(Vec::new(), |s| of(DimensionKind::TheNether, &mut s.nether_deltas.iter().map(|d| (d.0, d.2)))));
            changed.extend(sv.map_or(Vec::new(), |s| of(DimensionKind::TheEnd, &mut s.end_deltas.iter().map(|d| (d.0, d.2)))));
            for (kind, text) in sv.map_or(&[][..], |s| &s.sections) {
                let there = crate::files::decode_base64(text).ok().and_then(|b| atomic_world::bulk::decode_sections(&b));
                changed.extend(there.into_iter().flatten().map(|s| (DimensionKind::from_u8(*kind), s.0)));
            }
            Settled::new(sv.and_then(|s| s.land.as_deref()), sv.map_or(&[], |s| &s.populated), changed)
        });
        // Remembered at once: from now on people see and change chunks that are not part of it.
        let ends_now = settled.is_some() && survival_save.as_ref().map_or(!deltas.is_empty(), |s| s.land.is_none());
        let source = terrain(DimensionKind::Overworld, meta.seed, level, None, settled.as_ref());
        let mut worlds = Worlds::new(TenantWorld::with_source(source), settled);
        let mut from = 0;
        for (older, sections) in sections {
            worlds.first.load_deltas(&deltas[from..older]);
            from = older;
            match sections {
                Some(l) => worlds.first.load_sections(l),
                None => tracing::error!("Some saved sections of {} are broken", meta.host),
            }
        }
        worlds.first.load_deltas(&deltas[from..]);
        let (saved_entities, saved_be_extra, saved_rules) = survival_save
            .as_ref()
            .map(|sv| (sv.entities.clone(), sv.block_entity_extra.clone(), sv.gamerules.clone()))
            .unwrap_or_default();

        let mut block_entities = crate::vanilla::block_entities::BlockEntities::default();
        let mut offline_survival = FxHashMap::default();
        let saved_running = survival_save.as_mut().map_or(Vec::new(), |s| std::mem::take(&mut s.running));
        let world_spawn = survival_save.as_ref().and_then(|s| s.world_spawn);
        let mut state = survival_save.as_ref().and_then(|s| s.state.clone()).unwrap_or_default();
        state.weather.prepare();
        let sequences = survival_save.as_ref().map_or(Vec::new(), |s| s.sequences.clone());
        let mut scene = crate::scene::Scene::default();
        scene.load_rests(survival_save.as_ref().map_or(Vec::new(), |s| s.rests.clone()));
        let populated = crate::mob::spawner::Populated::load(
            spawn_ambient_mobs && settings.ambient_mobs,
            survival_save.as_ref().map_or(&[], |s| &s.populated),
        );

        if let Some(sv) = survival_save {
            block_entities = hydrate_block_entities(&sv.block_entities, World::FIRST).into();
            for p in sv.players {
                if let Ok(u) = Uuid::parse_str(&p.uuid) {
                    offline_survival.insert(u, Arc::new(p));
                }
            }
            for (dim, deltas) in [(Dimension::THE_NETHER, sv.nether_deltas), (Dimension::THE_END, sv.end_deltas)] {
                if !deltas.is_empty() {
                    let deltas: Vec<(BlockPos, u16)> = deltas.into_iter().map(|(x, y, z, s)| (BlockPos::new(x, y, z), s)).collect();
                    worlds.get_mut(dim).load_deltas(&deltas);
                }
            }
            for (kind, text) in sv.sections {
                match crate::files::decode_base64(&text).ok().and_then(|b| atomic_world::bulk::decode_sections(&b)) {
                    Some(l) => worlds.get_mut(World::FIRST.dimension(DimensionKind::from_u8(kind))).load_sections(l),
                    None => tracing::error!("Some saved sections of {} are broken", meta.host),
                }
            }
        }
        for dim in World::FIRST.dimensions() {
            let painted = crate::vanilla::cmd_more::painted(&state.painted, dim.kind);
            if !painted.is_empty() {
                worlds.get_mut(dim).painted = painted;
            }
        }

        let mobs = Vec::new();
        let loot = Arc::new(atomic_world::loot::Sequences::new(meta.seed as i64, &sequences));
        worlds.all_mut().for_each(|w| w.loot = loot.clone());

        let host = meta.host.clone();
        let mut console_logs = VecDeque::with_capacity(64);
        console_logs.push_back(ConsoleLine {
            ts: now_epoch(),
            level: "INFO".into(),
            text: format!(
                "World {} woke from storage ({} persisted block deltas, seed={})",
                host,
                deltas.len(),
                meta.seed
            ),
        });

        let rt = Arc::new(Self {
            tenant_hash,
            host,
            compression,
            next_entity_id: AtomicI32::new(10),
            online_count: AtomicU32::new(0),
            last_active_tick: AtomicU64::new(current_tick),
            pinned_hot: AtomicBool::new(false),
            joining: Default::default(),
            game_time: AtomicU64::new(meta.world_age.max(0) as u64),
            interner,
            assets,
            home: home.clone(),
            saver,
            packs_ready: Default::default(),
            inner: Mutex::new(TenantInner {
                meta,
                settings,
                access,
                home,
                plugins: None,
                edits: Default::default(),
                worlds,
                block_entities,
                players: FxHashMap::default(),
                offline_players,
                offline_survival,
                mobs,
                vehicles: Vec::new(),
                dropped_items: Vec::new(),
                primed_tnts: Vec::new(),
                xp_orbs: Vec::new(),
                falling_blocks: Vec::new(),
                bells: Vec::new(),
                first_raining: state.weather.raining(),
                first_thundering: state.weather.thundering(),
                world_spawn,
                first_sleep: Default::default(),
                pending_player_breaks: Vec::new(),
                arrows: Vec::new(),
                cloud_victims: Default::default(),
                first_visits: Default::default(),
                console_logs,
                empty_since_tick: None,
                last_flush_tick: current_tick,
                saved_running: false,
                selected: Mutex::default(),
                survival_dirty: ends_now,
                tick_rate: Default::default(),
                gamerules: Default::default(),
                exec_source: None,
                speaker: None,
                quiet: false,
                outcome: (false, 0),
                flow: Default::default(),
                packs: Default::default(),
                packs_new: false,
                packs_taken: 0,
                last_entity: -1,
                no_save: false,
                arrivals: Vec::new(),
                unseen: false,
                tickets: Default::default(),
                naps: Default::default(),
                unpopulated: Vec::new(),
                result: None,
                pending_dim_teleports: Vec::new(),
                pending_dim_looks: Vec::new(),
                scoreboard: match std::mem::take(&mut state.objectives) {
                    l if l.is_empty() => std::mem::take(&mut state.board),
                    l => crate::vanilla::scoreboard::from_old(l, std::mem::take(&mut state.scores)),
                },
                state,
                access_dirty: false,
                block_entity_extra: FxHashMap::default(),
                campfires: FxHashSet::default(),
                sculk: Default::default(),
                generic_entities: Vec::new(),
                extras: FxHashMap::default(),
                leashes: FxHashMap::default(),
                populated,
                dying: Vec::new(),
                doomed: Vec::new(),
                changed: Default::default(),
                near: None,
                waypoints: Vec::new(),
                tracked: FxHashMap::default(),
                riding: Default::default(),
                portals: Default::default(),
                hooks: Vec::new(),
                waypoint_ends: Vec::new(),
            piston_moved: Vec::new(),
            inhabited: FxHashMap::default(),
            scene,
            }),
        });
        rt.inner.lock().resume(World::FIRST, saved_running);
        if !saved_entities.is_empty() || !saved_be_extra.is_empty() || !saved_rules.is_empty() {
            let mut g = rt.inner.lock();
            crate::vanilla::persist::restore_entities(&rt, &mut g, &saved_entities, World::FIRST);
            crate::vanilla::persist::restore_block_extras(&mut g, &saved_be_extra, World::FIRST);
            g.gamerules.apply_saved(&saved_rules);
        }
        rt.inner.lock().settle_sky(World::FIRST);
        rt.wake_worlds(&mut rt.inner.lock());
        rt
    }

    pub fn online_players(&self) -> usize {
        self.online_count.load(Ordering::Relaxed) as usize
    }

    pub(crate) fn compression(&self) -> Option<usize> {
        self.compression
    }

    /// The first of as many ids in a row.
    pub(crate) fn next_entity_ids(&self, n: i32) -> i32 {
        self.next_entity_id.fetch_add(n, Ordering::Relaxed)
    }

    pub(crate) fn alloc_entity_id(&self) -> i32 {
        self.next_entity_id.fetch_add(1, Ordering::Relaxed)
    }

    /// Generate the terrain a joining player lands on. Runs without the tenant lock, so nobody
    /// already playing waits for it.
    pub fn prepare_join(&self, uuid: Uuid, at: Option<&Arrival>) {
        let (dim, source, at) = {
            let guard = self.inner.lock();
            let landing = match at.and_then(|at| guard.arrival_at(at).ok()) {
                Some(place) => Landing { dim: place.dim, at: Some(place.at) },
                None => guard.landing(uuid),
            };
            (landing.dim, guard.source_for(landing.dim), landing.at)
        };
        let (x, z) = match at {
            Some(p) => (p.x.floor() as i32, p.z.floor() as i32),
            None => {
                // The search for the spawn of a new world goes through its terrain.
                source.spawn();
                let spawn = self.inner.lock().spawn_point(dim);
                (spawn.x, spawn.z)
            }
        };
        let center = ChunkPos::from_block(x, z);
        let core: Vec<ChunkPos> =
            (-1..=1).flat_map(|dx| (-1..=1).map(move |dz| ChunkPos::new(center.x + dx, center.z + dz))).collect();
        let bases = source.chunks(&core);
        let mut guard = self.inner.lock();
        let w = guard.world_for_mut(dim);
        for (c, b) in core.into_iter().zip(bases) {
            w.pinned.insert(c, b);
        }
    }

    /// Add a newly configured player into this isolated tenant (< 40us lock hold; ZERO chunk encoding under lock!).
    pub fn add_player(
        &self,
        uuid: Uuid,
        username: String,
        client: crate::vanilla::player_sync::ClientInfo,
        profile: ProfileProperties,
        requested_vd: i32,
        max_vd: i32,
        tx: crate::net::PacketTx,
        control: Option<Control>,
        from: Option<String>,
        at: Option<&Arrival>,
    ) -> Result<PlayerJoinPlan, (TransferError, &'static str)> {
        let properties = match &self.home {
            Some(home) => crate::wardrobe::worn(&home.layout, uuid, &username, &profile),
            None => profile.clone(),
        };
        // Somebody who is still here from another connection leaves first (duplicate_login).
        let old: Vec<i32> = self.inner.lock().players.values().filter(|p| p.uuid == uuid).map(|p| p.entity_id).collect();
        for eid in old {
            if let Some(p) = self.inner.lock().players.get(&eid) {
                let _ = p.tx.try_send(encode_play_disconnect_text(&Text::tr("multiplayer.disconnect.duplicate_login", vec![]), self.compression));
            }
            self.remove_player(eid, 0);
        }
        let mut guard = self.inner.lock();
        guard.check_join(uuid, &username, client.address)?;
        let arrives = at.map(|at| guard.arrival_at(at)).transpose().map_err(|why| (why, "The place to arrive at is gone"))?;
        self.ensure_plugins(&mut guard);
        let first_time = !guard.offline_players.contains_key(&uuid);

        let entity_id = self.alloc_entity_id();
        let landing = match arrives {
            Some(place) => Landing { dim: place.dim, at: Some(place.at) },
            None => guard.landing(uuid),
        };
        let dimension = landing.dim;
        let eff_max_vd = max_vd.min(guard.view_distance(dimension).max(2));
        let vd = requested_vd.clamp(2, eff_max_vd);
        let mut inventory = PlayerInventory::new_empty();
        let mut vitals = PlayerVitals::default();
        let mut restored_attributes = Vec::new();
        let mut restored_respawn = None;
        let mut warned = crate::vanilla::sculk::Warned::default();
        let mut shoulders = None;
        let mut flew = false;
        let mut restored_tags = Vec::new();
        let mut adv = crate::vanilla::advancements::Progress::default();

        if let Some(sv) = guard.offline_survival.get(&uuid).cloned() {
            inventory = PlayerInventory::from_sparse_vec(&sv.inventory);
            for (idx, it) in &sv.ender_chest {
                if (*idx as usize) < 27 {
                    inventory.ender_chest[*idx as usize] = it.clone().into();
                }
            }
            vitals.health = sv.health.clamp(1.0, 1024.0);
            vitals.food = sv.food.clamp(0, 20);
            vitals.saturation = sv.saturation.clamp(0.0, 20.0);
            match (sv.xp_level, sv.xp_progress) {
                (Some(l), Some(p)) => {
                    vitals.xp_level = l;
                    vitals.xp_progress = p;
                    vitals.xp_total = sv.xp_total;
                }
                _ => vitals.add_xp(sv.xp_total),
            }
            vitals.exhaustion = sv.exhaustion;
            for &(id, amp, dur) in &sv.effects {
                vitals.effects.add(id, amp, dur);
            }
            restored_attributes = sv.attributes.clone();
            restored_tags = sv.tags.clone();
            adv = crate::vanilla::advancements::Progress::load(&sv.advancements, &sv.recipes);
            adv.seen_credits = sv.seen_credits;
            flew = sv.flying;
            warned = sv.warned;
            shoulders = crate::vanilla::shoulders::Shoulders::load(&sv.shoulders);
            adv.stats = crate::vanilla::stats::Stats::load(&sv.stats);
            restored_respawn = sv.respawn;
        }

        let (held_slot, gamemode) = guard.offline_players.get(&uuid).map_or((0, guard.meta.gamemode), |p| (p.held_slot, p.gamemode));
        let Spot { x, y, z, yaw, pitch } = match landing.at {
            Some(at) => at,
            // Known since `prepare_join`.
            None => {
                let spawn = guard.spawn_point(dimension);
                let radius = guard.rules(dimension).get_int(crate::vanilla::gamerules::rule::SPAWN_RADIUS);
                let adventure = guard.meta.gamemode == 2;
                Spot::on(crate::vanilla::respawn::adjust_spawn(guard.world_for_mut(dimension), spawn, radius, adventure))
            }
        };

        let center = ChunkPos::from_block(x.floor() as i32, z.floor() as i32);
        let comp = self.compression;

        let mut chunk_coords = Vec::with_capacity(((2 * vd + 1) * (2 * vd + 1)) as usize);
        for dz in -vd..=vd {
            for dx in -vd..=vd {
                chunk_coords.push((
                    dx * dx + dz * dz,
                    dx.abs().max(dz.abs()),
                    ChunkPos::new(center.x + dx, center.z + dz),
                ));
            }
        }
        chunk_coords.sort_unstable_by_key(|(d2, _, _)| *d2);

        let mut core_chunks = Vec::with_capacity(9);
        // Outer ring streams through the paced vanilla chunk sender (snapshotted at send time).
        let mut outer_pending = Vec::with_capacity(chunk_coords.len().saturating_sub(9));
        let mut loaded_chunks = FxHashSet::default();
        loaded_chunks.reserve(chunk_coords.len());

        let world_ref = guard.world_for_mut(dimension);
        for (_, chebyshev, cpos) in chunk_coords {
            loaded_chunks.insert(cpos);
            if chebyshev <= 1 {
                world_ref.find_devices(cpos);
                core_chunks.push((cpos, world_ref.snapshot(cpos)));
            } else {
                outer_pending.push(cpos);
            }
        }

        tracing::info!(instance = self.whereabouts(), "{username} joined the game");
        guard.push_log(
            "INFO",
            format!("{username} joined {} (entity #{entity_id})", dimension.registry_name()),
        );
        for m in guard.mobs.iter_mut().filter(|m| m.owner_uuid == Some(uuid)) {
            if let MobExtra::Tamed { owner_eid } = &mut m.extra {
                *owner_eid = entity_id;
            }
        }
        guard.players.insert(
            entity_id,
            ConnectedPlayer {
                entity_id,
                uuid,
                username,
                control,
                leaves_to: None,
                sidebar: None,
                plugin_bars: Vec::new(),
                asked: None,
                tab: None,
                compression: comp,
                dimension,
                x,
                y,
                z,
                yaw,
                pitch,
                on_ground: true,
                held_slot,
                gamemode,
                view_distance: vd,
                wanted_view: requested_vd,
                center_chunk: center,
                loaded_chunks,
                inventory,
                vitals,
                menu: None,
                own: Box::new(crate::vanilla::menus::Menu::inventory()),
                next_window_id: 0,
                portal_cooldown: 0,
                last_action: Instant::now(),
                won: false,
                chat_index: 0,
                prev_gamemode: -1,
                camera: None,
                locator: None,
                // GameType.updatePlayerAbilities: only creative leaves it as it was.
                flying: gamemode == 3 || gamemode == 1 && flew,
                client,
                properties,
                profile,
                sent: Default::default(),
                tracked: Vec::new(),
                ping: Default::default(),
                moves: crate::vanilla::player_move::Moves::at([x, y, z]),
                pending: Default::default(),
                editing_sign: None,
                combat: Vec::new(),
                last_death: None,
                shoulders,
                respawn: restored_respawn,
                omen_at: None,
                warned,
                sleep: Default::default(),
                tags: restored_tags,
                last_hurt_by: None,
                last_hurt_mob: None,
                client_wait: crate::vanilla::respawn::CLIENT_LOAD_TIMEOUT,
                last_attack_tick: 0,
                last_book: None,
                last_main: 0,
                adv: Box::new(adv),
                pushed: [0.0; 2],
                input: 0,
                shoved: None,
                rooted: false,
                secure_chat: false,
                hurt_marked: false,
                told_speed: [0.0; 3],
                bars: Vec::new(),
                dig: DigState::default(),
                riding_vehicle: None,
                is_gliding: false,
                glided: 0,
                use_item_start_tick: None,
                use_hand: 0,
                use_item_id: 0,
                item_cooldowns: Vec::new(),
                pose: 0,
                enchant_seed: (self.tenant_hash ^ (entity_id as u64)).wrapping_mul(2654435761) as i32,
                attributes: restored_attributes,
                // The phase-1 core batch is the first unacknowledged batch.
                chunk_sender: ChunkSender { waiting: outer_pending, unacked: 1, ..Default::default() },
                scene: Default::default(),
                tx,
            },
        );
        // These are sent at once, without the look at new chunks the others get.
        for (c, _) in &core_chunks {
            self.visit_map(&mut guard, dimension, *c);
        }
        guard.empty_since_tick = None;
        self.pinned_hot.store(false, Ordering::Relaxed);
        let header_packets = self.join_packets(&mut guard, entity_id);
        let spawn_sync_packet = match guard.players.get_mut(&entity_id) {
            Some(p) => crate::vanilla::player_move::teleport_packet(p, [x, y, z], (yaw, pitch), 0, comp),
            None => Bytes::new(),
        };
        let after_chunks: Vec<ChunkPos> = core_chunks.iter().map(|(c, _)| *c).collect();
        let after_chunks = crate::vanilla::block_sync::chunk_block_entities(&guard, dimension, &after_chunks, comp);
        self.online_count
            .store(guard.players.len() as u32, Ordering::Relaxed);
        self.update_room(&guard);
        self.player_joined(&mut guard, entity_id, first_time, from);

        Ok(PlayerJoinPlan {
            entity_id,
            source: guard.source_for(dimension),
            dimension,
            header_packets,
            spawn_sync_packet,
            core_chunks,
            after_chunks,
        })
    }

    /// Tell the Network who is here.
    fn update_room(&self, g: &TenantInner) {
        if let Some(home) = &self.home {
            *home.room.players.lock() = g.players.values().map(|p| (p.uuid, p.username.clone())).collect();
        }
    }

    /// `PlayerList.placeNewPlayer`: what the new player is told, and what the others are.
    fn join_packets(&self, g: &mut TenantInner, eid: i32) -> Vec<Bytes> {
        use crate::vanilla::gamerules::rule;
        use crate::vanilla::player_sync::{list_players, spawn_info};
        let comp = self.compression;
        let name = g.entity_view(eid).map(|e| e.display_name());
        let msg = Text::tr("multiplayer.player.joined", vec![name.unwrap_or(Text::lit(""))]).color("yellow");
        let msg = encode_system_chat_text(&msg, false, comp);
        let p = &g.players[&eid];
        let dim = p.dimension;
        let login = LoginInfo {
            entity_id: eid,
            hardcore: g.settings.hardcore,
            max_players: g.meta.max_players as i32,
            view_distance: p.view_distance,
            simulation_distance: g.view_distance(dim).clamp(2, 10),
            reduced_debug_info: g.rules(dim).get_bool(rule::REDUCED_DEBUG_INFO),
            respawn_screen: !g.rules(dim).get_bool(rule::DO_IMMEDIATE_RESPAWN),
            limited_crafting: g.rules(dim).get_bool(rule::DO_LIMITED_CRAFTING),
            more_dimensions: g.dimensions().skip(3).map(Dimension::registry_name).collect(),
            secure_chat: self.chat_is_its_own(g),
        };
        let mut out = vec![
            encode_login_play(&login, &spawn_info(g, dim, p.gamemode, p.prev_gamemode, p.last_death, 0), comp),
            encode_change_difficulty(g.difficulty(dim), false, comp),
            p.abilities(comp),
            encode_set_held_slot(p.held_slot as i8, comp),
            self.assets.recipes.clone(),
        ];
        out.extend(self.permission_packets(g, p));
        out.extend(self.recipe_book(p));
        out.extend(self.join_state_packets(g, p.uuid));
        out.push(encode_server_data(&Text::lit(g.meta.motd.clone()), comp));
        let visible = g.features().player_visibility;
        let announced = visible && g.features().join_messages;
        if announced {
            out.push(msg.clone());
        }
        out.push(list_players(self, g.players.values().filter(|o| visible || o.entity_id == eid), comp));
        out.extend(self.level_info(g, dim));
        out.push(encode_set_center_chunk(p.center_chunk.x, p.center_chunk.z, comp));
        out.push(encode_set_render_distance(p.view_distance, comp));
        out.push(encode_set_simulation_distance(login.simulation_distance, comp));
        out.push(encode_set_health(p.vitals.health, p.vitals.food, p.vitals.saturation, comp));
        out.push(encode_set_experience(p.vitals.xp_progress, p.vitals.xp_level, p.vitals.xp_total, comp));
        out.extend(self.player_info(g, p, false));

        let listed = list_players(self, std::iter::once(p), comp);
        for o in g.players.values().filter(|o| visible && o.entity_id != eid) {
            let _ = o.tx.try_send(listed.clone());
            if announced {
                let _ = o.tx.try_send(msg.clone());
            }
        }
        if let Some(p) = g.players.get_mut(&eid) {
            crate::vanilla::player_sync::mark_sent(p);
            p.secure_chat = login.secure_chat;
            p.vitals.health_changed();
        }
        out
    }

    /// Hand the survival state over to be written. Under the world's lock, so that a later state
    /// can never be overtaken by an earlier one.
    pub(crate) fn queue_save(&self, g: &mut TenantInner) {
        self.save(g, false);
    }

    fn save(&self, g: &mut TenantInner, regular: bool) {
        g.survival_dirty = false;
        if self.is_discarded() {
            return;
        }
        g.saved_running = g.is_running();
        if let (Some(folder), false) = (self.worlds_folder(), g.worlds.more.is_empty()) {
            for r in &mut g.worlds.more {
                if self.saver.0.take_failed(&folder.join(r.world.name())) {
                    r.saved = u64::MAX;
                }
            }
        }
        let job = SaveJob { data_dir: self.data_dir(), host: self.host.clone(), snapshot: g.snapshot(regular), away: self.away() };
        self.saver.0.submit(self.tenant_hash, job);
    }

    /// Where to save while the folder of the Instance is somewhere else.
    pub(crate) fn away(&self) -> Option<crate::reload::Away> {
        let home = self.home.as_ref().filter(|home| home.layout.network)?;
        Some(crate::reload::Away { instance: home.instance(), removed: home.layout.hypervisor()?.removed_dir() })
    }

    pub(crate) fn data_dir(&self) -> PathBuf {
        self.home.as_ref().map_or_else(|| self.saver.1.clone(), |home| home.instance().worlds.clone())
    }

    /// `survival/main`, if there is a Network.
    pub(crate) fn address(&self) -> Option<String> {
        self.home.as_ref().map(|home| home.place().address())
    }

    /// The address, or the hostname without a Network.
    pub(crate) fn whereabouts(&self) -> String {
        self.address().unwrap_or_else(|| self.host.clone())
    }

    pub fn remove_player(&self, entity_id: i32, current_tick: u64) -> Option<PersistedPlayerState> {
        let mut guard = self.inner.lock();
        let interner = self.interner.clone();
        self.wake_up(&mut guard, entity_id, true, false, &interner);
        let name = guard.entity_view(entity_id).map(|e| e.display_name());
        let leave_msg = Text::tr("multiplayer.player.left", vec![name.unwrap_or(Text::lit(""))]).color("yellow");
        self.stop_riding(&mut guard, entity_id);
        self.close_menu(&mut guard, entity_id, false, true);
        self.award_custom(&mut guard, entity_id, "leave_game", 1);
        let mut removed = guard.players.remove(&entity_id)?;
        self.update_room(&guard);
        if let Some(asked) = removed.asked.take() {
            self.dialog_gone(&mut guard, asked);
        }
        self.player_left(&mut guard, crate::plugins::values::player(&removed), removed.leaves_to.take());
        self.update_sleeping_players(&mut guard);
        guard.unpin_unseen();
        let saved = PersistedPlayerState {
            uuid: removed.uuid,
            x: removed.x,
            y: removed.y,
            z: removed.z,
            yaw: removed.yaw,
            pitch: removed.pitch,
            held_slot: removed.held_slot,
            gamemode: removed.gamemode,
        };
        guard.offline_players.insert(removed.uuid, saved);

        // Vanilla saves every player's full state (no "default state" shortcut).
        guard.offline_survival.insert(
            removed.uuid,
            Arc::new(build_player_survival_record(
                removed.uuid,
                removed.dimension,
                &removed.vitals,
                &removed.inventory,
                &removed.attributes,
                removed.respawn,
                &removed.tags,
                &removed.adv,
                removed.warned,
                removed.shoulders.as_deref(),
                removed.flying,
            )),
        );

        let comp = self.compression;
        let rm_info = encode_player_info_remove(&[removed.uuid], comp);
        let leave_msg = encode_system_chat_text(&leave_msg, false, comp);
        let visible = guard.features().player_visibility;
        let announced = guard.features().join_messages;
        for other in guard.players.values().filter(|_| visible) {
            let _ = other.tx.try_send(rm_info.clone());
            if announced {
                let _ = other.tx.try_send(leave_msg.clone());
            }
        }

        tracing::info!(instance = self.whereabouts(), "{} left the game", removed.username);
        guard.push_log("INFO", format!("{} left the game", removed.username));
        let count = guard.players.len() as u32;
        self.online_count.store(count, Ordering::Relaxed);
        if count == 0 {
            guard.empty_since_tick = Some(current_tick);
        }
        self.queue_save(&mut guard);
        Some(saved)
    }

    pub(crate) fn spawn_dropped_item_locked(
        &self,
        guard: &mut TenantInner,
        dim: Dimension,
        item: ItemStack,
        x: f64,
        y: f64,
        z: f64,
    ) {
        if item.is_empty() {
            return;
        }
        let eid = self.alloc_entity_id();
        let uuid = Uuid::new_v4();
        guard.dropped_items.push(DroppedItemEntity { no_gravity: false, fall_distance: 0.0,
            entity_id: eid,
            uuid,
            dimension: dim,
            item,
            x,
            y,
            z,
            pickup_delay: 10,
            age_ticks: 0,
            health: crate::vanilla::lying::HEALTH,
            fire: 0,
            // ItemEntity(level, x, y, z, stack): random(-0.1..0.1), 0.2, random(-0.1..0.1)
            vx: rnd_unit(eid as u64 ^ 0xA1) * 0.2 - 0.1,
            vy: 0.2,
            vz: rnd_unit(eid as u64 ^ 0xB7) * 0.2 - 0.1,
            on_ground: false,
            tick_count: 0,
            in_water: false,
            water_h: 0.0,
            lava_h: 0.0,
            step: None,
        });
    }

    /// `LivingEntity.drop`: throw an item where a player looks, or anywhere around it.
    pub(crate) fn throw_item(&self, g: &mut TenantInner, eid: i32, item: ItemStack, around: bool) {
        let Some(p) = g.players.get(&eid) else { return };
        let (dim, x, y, z, yaw, pitch) = (p.dimension, p.x, p.y, p.z, p.yaw, p.pitch);
        let eye = if p.pose == 5 { 1.27f32 } else { 1.62 };
        let n = g.dropped_items.len();
        self.spawn_dropped_item_locked(g, dim, item, x, y + eye as f64 - 0.3f32 as f64, z);
        if g.dropped_items.len() == n {
            return;
        }
        let w = g.world_for_mut(dim);
        let v = if around {
            let (f, a) = (w.rand_f32() * 0.5, w.rand_f32() * std::f32::consts::TAU);
            [-a.sin() * f, 0.2, a.cos() * f]
        } else {
            let (p, y) = (pitch.to_radians(), yaw.to_radians());
            let (a, f) = (w.rand_f32() * std::f32::consts::TAU, 0.02 * w.rand_f32());
            [
                -y.sin() * p.cos() * 0.3 + a.cos() * f,
                -p.sin() * 0.3 + 0.1 + (w.rand_f32() - w.rand_f32()) * 0.1,
                y.cos() * p.cos() * 0.3 + a.sin() * f,
            ]
        };
        let it = g.dropped_items.last_mut().unwrap();
        (it.vx, it.vy, it.vz) = (v[0] as f64, v[1] as f64, v[2] as f64);
        it.pickup_delay = 40;
        let id = it.entity_id;
        // setThrower
        if let Some(u) = g.players.get(&eid).map(|p| p.uuid) {
            g.extras.entry(id).or_default().put("Thrower", crate::vanilla::entity_nbt::uuid_tag(u));
        }
    }

    /// One after the other, as in vanilla: who explodes first pushes the others before they move in this tick.
    fn tick_primed_tnt(&self, g: &mut TenantInner, interner: &SectionInterner) {
        let mut ticked = FxHashMap::<Dimension, u32>::default();
        // TNT lit meanwhile goes to the end and waits for the next tick.
        let (mut i, mut left) = (0, g.primed_tnts.len());
        while left > 0 && i < g.primed_tnts.len() {
            left -= 1;
            let TenantInner { primed_tnts, worlds, .. } = &mut *g;
            let t = &mut primed_tnts[i];
            let Some(w) = worlds.get(t.dimension) else {
                i += 1;
                continue;
            };
            if w.awake(t.x, t.z) {
                let n = ticked.entry(t.dimension).or_default();
                *n += 1;
                if *n > MAX_TNT_TICKS {
                    i += 1;
                    continue;
                }
            }
            if !crate::vanilla::entity_tick::tick_tnt(w, t) {
                i += 1;
                continue;
            }
            let t = primed_tnts.remove(i);
            if !g.rules(t.dimension).get_bool(crate::vanilla::gamerules::rule::TNT_EXPLODES) {
                continue;
            }
            // PrimedTnt.explode(): center at getY(0.0625)
            let at = (t.x, t.y + 0.0625 * 0.98, t.z);
            let power = g.extras.get(&t.entity_id).and_then(|x| x.get("explosion_power")).and_then(crate::vanilla::nbt::Tag::as_f64);
            let power = power.map_or(4.0, |p| (p as f32).clamp(0.0, 128.0));
            self.explode(g, t.dimension, at, Blast::new(power, Interaction::Tnt), interner);
        }
    }

    /// `TntBlock.prime`; TNT set off by an explosion makes no sound.
    pub(crate) fn prime_tnt(&self, guard: &mut TenantInner, dim: Dimension, pos: BlockPos) {
        self.spawn_primed_tnt_locked(guard, dim, pos);
        let at = (pos.x as f64 + 0.5, pos.y as f64, pos.z as f64 + 0.5);
        guard.play_sound(dim, at, "entity.tnt.primed", SOUND_BLOCKS, 1.0, 1.0, None, self.compression);
        guard.block_event(dim, Event::PrimeFuse, pos, -1);
    }

    pub(crate) fn spawn_primed_tnt_locked(&self, guard: &mut TenantInner, dim: Dimension, pos: BlockPos) {
        let eid = self.alloc_entity_id();
        let uuid = Uuid::new_v4();
        let x = pos.x as f64 + 0.5;
        let y = pos.y as f64 + 0.05;
        let z = pos.z as f64 + 0.5;
        // PrimedTnt(level, x, y, z, owner): random horizontal kick + 0.2 up
        let ang = rnd_unit(eid as u64 ^ 0x7A7) * std::f64::consts::TAU;
        let (vx, vy, vz) = (-ang.sin() * 0.02, 0.2, -ang.cos() * 0.02);
        guard.primed_tnts.push(PrimedTntEntity { no_gravity: false, fall_distance: 0.0,
            entity_id: eid,
            uuid,
            dimension: dim,
            x,
            y,
            z,
            fuse_ticks: 80,
            vx,
            vy,
            vz,
            on_ground: false,
        });
    }

    pub(crate) fn broadcast_world_events_locked(
        &self,
        guard: &mut TenantInner,
        dim: Dimension,
        ev: WorldMutationEvents,
    ) {
        let comp = self.compression;
        for (pos, _) in ev.block_updates {
            guard.block_changed(dim, pos);
        }
        for tnt_pos in ev.ignited_tnt {
            self.prime_tnt(guard, dim, tnt_pos);
        }
        // Blocks broken by block updates (Level.destroyBlock): break particles + drops
        for (pos, old) in ev.destroyed {
            guard.level_event(dim, 2001, pos, old as i32, false, comp);
            let (be, extra) = self.take_block_entity(guard, dim, pos);
            let d = Drop { be: be.as_ref(), extra: extra.as_ref(), ..Drop::plain(old) };
            self.drop_block(guard, dim, pos, &d);
        }
        // Block.dropResources without break particles (fluid wash-out, leaf decay, rails)
        for (pos, old) in ev.drops {
            self.drop_block(guard, dim, pos, &Drop::plain(old));
        }
        for i in 0..ev.piston_moves.len() {
            self.piston_moves(guard, dim, &ev.piston_moves[i..]);
        }
        for (pos, due) in ev.command_blocks {
            let interner = self.interner.clone();
            if due {
                self.command_block_tick(guard, dim, pos, &interner);
            } else {
                self.command_block_power(guard, dim, pos, &interner);
            }
        }
        if !guard.block_entities.brushing.is_empty() {
            let interner = self.interner.clone();
            for pos in ev.brushable_resets {
                self.brush_reset(guard, dim, pos, &interner);
            }
        }
        for (id, pos, data) in ev.level_events {
            guard.level_event(dim, id, pos, data, false, comp);
        }
        for (name, pos, volume, pitch) in ev.sounds {
            let at = (pos.x as f64 + 0.5, pos.y as f64 + 0.5, pos.z as f64 + 0.5);
            guard.play_sound(dim, at, name, SOUND_BLOCKS, volume, pitch, None, comp);
        }
        for (pos, name, count) in ev.items {
            if let Some(id) = atomic_data::item_id_by_name(name) {
                self.pop_resource(guard, dim, pos, ItemStack::new(id as i32, count));
            }
        }
        for extra in ev.placed {
            self.adopt_placed(guard, dim, extra);
        }
        for (name, pos, _facing) in ev.spawns {
            let mut nbt = crate::vanilla::nbt::Compound::new();
            if matches!(name, "turtle" | "sniffer" | "happy_ghast") {
                nbt.put("Age", crate::vanilla::nbt::Tag::Int(-24000));
            }
            let at = (pos.x as f64 + 0.5, pos.y as f64, pos.z as f64 + 0.5);
            self.summon_entity(guard, dim, name, at, &nbt);
        }
        for pos in ev.entity_checks {
            self.block_entity_check_locked(guard, dim, pos);
        }
        for (pos, id, param, block) in ev.block_events {
            if id == 1 && atomic_data::block_def(block).name == "bell" {
                self.bell_rings(guard, dim, pos);
            }
            guard.broadcast_near(dim, pos, 64.0, -1, encode_block_event(pos, id, param, block as i32, comp));
        }
        for (pos, state) in ev.falling_blocks {
            let (x, y, z) = (pos.x as f64 + 0.5, pos.y as f64, pos.z as f64 + 0.5);
            self.spawn_falling_block_locked(guard, dim, (x, y, z), (0.0, 0.0, 0.0), state, true, None);
        }
        // DispenserBlock.dispenseFrom for dispensers/droppers whose scheduled tick fired
        for dpos in ev.triggered_dispensers {
            self.dispense_from(guard, dim, dpos);
        }
        for pos in ev.golem_checks {
            self.build_golem(guard, dim, pos);
        }
        for h in ev.heard {
            guard.hear(dim, h);
        }
        for pos in ev.note_blocks {
            let interner = self.interner.clone();
            self.play_note(guard, dim, pos, -1, &interner);
        }
        for (pos, st) in ev.shrieked {
            self.shriek_over(guard, dim, pos, st);
        }
        if !ev.asks.is_empty() {
            self.answer_asks(guard, dim, ev.asks);
        }
    }

    /// Copy game rules, weather and time of day into the per-dimension block engine state.
    pub(crate) fn refresh_level_env_locked(&self, guard: &mut TenantInner) {
        use crate::vanilla::gamerules::rule;
        use atomic_plugin_api::EventKind;
        let asked = |kind| crate::plugins::listens(guard, kind, atomic_plugin_api::Phase::Before);
        let asks = atomic_world::asks::Asks {
            pistons: asked(EventKind::PistonMove),
            liquids: asked(EventKind::LiquidFlow),
            fire: asked(EventKind::BlockFire),
        };
        for world in guard.world_list() {
            let dim = world.dimension(DimensionKind::Overworld);
            let (darken, celestial) = sky_darken_and_angle(guard, dim);
            let day = guard.day_time(dim).rem_euclid(24_000);
            let r = guard.rules(dim);
            let env = atomic_world::overlay::LevelEnv {
                water_source_conversion: r.get_bool(rule::WATER_SOURCE_CONVERSION),
                lava_source_conversion: r.get_bool(rule::LAVA_SOURCE_CONVERSION),
                do_fire_tick: r.get_bool(rule::DO_FIRE_TICK),
                fire_far_away: r.get_bool(rule::ALLOW_FIRE_TICKS_AWAY_FROM_PLAYER),
                do_vines_spread: r.get_bool(rule::DO_VINES_SPREAD),
                do_mob_spawning: r.get_bool(rule::DO_MOB_SPAWNING),
                tnt_explodes: r.get_bool(rule::TNT_EXPLODES),
                raining: guard.raining(dim),
                thundering: guard.thundering(dim),
                difficulty: guard.difficulty(dim),
                sky_darken: darken.clamp(0, 15) as u8,
                natural_night: (12_600..=23_400).contains(&day),
                turtle_egg_window: celestial > 0.65 && celestial < 0.69,
                asks,
            };
            for dim in world.dimensions() {
                if let Some(w) = guard.worlds.existing_mut(dim).filter(|w| w.env != env) {
                    w.env = env;
                }
            }
        }
    }

    /// Re-check entities on a plate, button, tripwire or detector rail (`checkPressed`).
    fn block_entity_check_locked(&self, guard: &mut TenantInner, dim: Dimension, pos: BlockPos) {
        let st = guard.world_for(dim).map(|w| w.get_block(pos)).unwrap_or(blocks::AIR);
        let name = atomic_data::block_def_for_state(st).name;
        let ev = match name {
            n if n == "tripwire" || n.ends_with("_plate") || n.ends_with("_button") => return self.still_pressed(guard, dim, pos),
            "detector_rail" => {
                let (occupied, signal) = crate::vanilla::minecart::on_detector(guard, dim, pos);
                let now = guard.meta.world_age.max(0) as u64;
                guard.world_for_mut(dim).redstone_action(now, &self.interner, |w, cx| {
                    if signal == 0 {
                        w.container_signals.remove(&pos);
                    } else {
                        w.container_signals.insert(pos, signal);
                    }
                    atomic_world::rails::detector_check(w, cx, pos, occupied)
                })
            }
            _ => return,
        };
        self.broadcast_world_events_locked(guard, dim, ev);
    }

    /// A movement packet; absent parts stay as they are.
    #[allow(clippy::too_many_arguments)]
    pub fn handle_move(
        &self,
        entity_id: i32,
        x: Option<f64>,
        y: Option<f64>,
        z: Option<f64>,
        yaw: Option<f32>,
        pitch: Option<f32>,
        on_ground: bool,
        _interner: &SectionInterner,
    ) {
        let mut guard = self.inner.lock();
        let at = |g: &TenantInner| g.players.get(&entity_id).map_or([0.0; 3], |p| [p.x, p.y, p.z]);
        let from = at(&guard);
        if !self.move_player(&mut guard, entity_id, [x, y, z], yaw.zip(pitch), on_ground) {
                return;
        }
        let to = at(&guard);
        if (0..3).map(|i| (to[i] - from[i]).powi(2)).sum::<f64>() > 1.0e-5f32 as f64 {
            if let Some(p) = guard.players.get_mut(&entity_id) {
                p.last_action = Instant::now();
            }
        }

        self.follow_player(&mut guard, entity_id);
    }

    /// Load and forget chunks after a player's center or view distance changed.
    pub(crate) fn update_view(&self, g: &mut TenantInner, eid: i32) {
        let comp = self.compression;
        let Some(p) = g.players.get_mut(&eid) else { return };
        let (vd, center) = (p.view_distance, p.center_chunk);
        let desired: FxHashSet<ChunkPos> =
            (-vd..=vd).flat_map(|dz| (-vd..=vd).map(move |dx| ChunkPos::new(center.x + dx, center.z + dz))).collect();
        let to_load: Vec<ChunkPos> = desired.difference(&p.loaded_chunks).copied().collect();
        let to_unload: Vec<ChunkPos> = p.loaded_chunks.difference(&desired).copied().collect();
        for c in &to_unload {
            p.loaded_chunks.remove(c);
            // PlayerChunkSender.dropChunk: a chunk never sent needs no forget packet
            if !p.chunk_sender.drop_chunk(*c) {
                let _ = p.tx.try_send(encode_unload_chunk(c.x, c.z, comp));
            }
        }
        for c in to_load {
            p.loaded_chunks.insert(c);
            p.chunk_sender.waiting.push(c);
        }
        if !to_unload.is_empty() {
            g.unpin_unseen();
        }
    }

    /// `ServerPlayer.teleport` into another dimension. `rel` has the [`relative`] flags of the
    /// position packet.
    pub(crate) fn change_dimension(&self, guard: &mut TenantInner, entity_id: i32, target_dim: Dimension, pos: [f64; 3], rot: (f32, f32), rel: u32) {
        let comp = self.compression;
        let Some((old_dim, gm, wanted, tx)) = guard.players.get(&entity_id).map(|p| (p.dimension, p.gamemode, p.wanted_view, p.tx.clone())) else {
            return;
        };
        if old_dim == target_dim {
            return;
        }
        let vd = wanted.clamp(2, guard.view_distance(target_dim).max(2));
        let [nx, ny, nz] = pos;
        guard.world_for_mut(target_dim);
        self.close_menu(guard, entity_id, true, false);
        // ServerPlayer.teleport: the respawn packet comes first, then everything is forgotten.
        let info = {
            let p = &guard.players[&entity_id];
            crate::vanilla::player_sync::spawn_info(guard, target_dim, gm, p.prev_gamemode, p.last_death, p.portal_cooldown)
        };
        let _ = tx.try_send(encode_respawn(&info, 3, comp));
        let _ = tx.try_send(encode_change_difficulty(guard.difficulty(target_dim), false, comp));
        for b in self.permission_packets(guard, &guard.players[&entity_id]) {
            let _ = tx.try_send(b);
        }
        self.forget_chunks(guard, entity_id);
        self.forget_entities(guard, entity_id, true);

        let nc = ChunkPos::from_block(nx.floor() as i32, nz.floor() as i32);
        let mut loaded = FxHashSet::default();
        let mut coords = Vec::new();
        for dz in -vd..=vd {
            for dx in -vd..=vd {
                let c = ChunkPos::new(nc.x + dx, nc.z + dz);
                loaded.insert(c);
                coords.push(c);
            }
        }

        let left = guard.players.get(&entity_id).map(|p| (p.dimension, [p.x, p.y, p.z]));
        if let Some(p) = guard.players.get_mut(&entity_id) {
            // The new dimension's chunks stream through the paced sender.
            p.chunk_sender.pending.clear();
            p.chunk_sender.waiting = coords;
            p.dimension = target_dim;
            p.view_distance = vd;
            p.x = nx;
            p.y = ny;
            p.z = nz;
            p.center_chunk = nc;
            p.loaded_chunks = loaded;
            p.vitals.fall_distance = 0.0;
            p.client_wait = crate::vanilla::respawn::CLIENT_LOAD_TIMEOUT;
        }
        guard.survival_dirty = true;
        guard.unpin_unseen();
        if let Some((from, at)) = left {
            self.changed_dimension(guard, entity_id, from, at);
        }

        let _ = tx.try_send(encode_set_center_chunk(nc.x, nc.z, comp));
        let _ = tx.try_send(encode_set_render_distance(vd, comp));
        for b in guard.other_world_packets(old_dim, target_dim, comp) {
            let _ = tx.try_send(b);
        }
        if let Some(p) = guard.players.get_mut(&entity_id) {
            crate::vanilla::player_move::send_teleport(p, [nx, ny, nz], rot, rel, comp);
        }

        if let Some(p) = guard.players.get_mut(&entity_id) {
            p.use_item_start_tick = None;
            p.sent = Default::default();
            p.vitals.sent_health.1 = -1;
            p.vitals.dirty_xp = true;
        }
        let p = &guard.players[&entity_id];
        let mut out = vec![p.abilities(comp)];
        out.extend(self.level_info(guard, target_dim));
        out.extend(self.player_info(guard, p, true));
        for b in out {
            let _ = tx.try_send(b);
        }
        if let Some(p) = guard.players.get_mut(&entity_id) {
            crate::vanilla::player_sync::mark_sent(p);
        }

    }

    pub fn handle_dig(
        &self,
        entity_id: i32,
        action: &PlayerActionPacket,
        current_tick: u64,
        interner: &SectionInterner,
    ) {
        let mut guard = self.inner.lock();
        let comp = self.compression;
        let Some((dim, gamemode)) = guard.players.get(&entity_id).map(|p| {
            (p.dimension, p.gamemode)
        }) else {
            return;
        };

        guard.acts(entity_id);

        // ServerGamePacketListenerImpl.ackBlockChangesUpTo
        let ack = |g: &mut TenantInner, sequence: i32| {
            if let Some(p) = g.players.get_mut(&entity_id) {
                p.pending.ack = p.pending.ack.max(sequence);
            }
        };

        // SWAP_ITEM_WITH_OFFHAND
        if action.status == 6 {
            if !self.may_swap(&mut guard, entity_id) {
                return;
            }
            if let Some(p) = guard.players.get_mut(&entity_id).filter(|p| p.gamemode != 3) {
                p.inventory.slots.swap(36 + (p.held_slot as usize % 9), 45);
                p.use_item_start_tick = None;
                guard.survival_dirty = true;
            }
            return;
        }

        // Status 3/4: Drop held item stack/single via Q key!
        if action.status == 3 || action.status == 4 {
            let drop_all = action.status == 3;
            let plan = guard.players.get(&entity_id).map(|p| p.inventory.hotbar_slot(p.held_slot));
            let plan = plan.map(|s| ItemStack { count: if drop_all { s.count } else { s.count.min(1) }, ..s });
            if plan.is_some_and(|s| !s.is_empty() && !self.may_drop(&mut guard, entity_id, &s)) {
                // The client has thrown it already.
                guard.resend_hand(entity_id, 0);
                return;
            }
            let dropped = if let Some(p) = guard.players.get_mut(&entity_id) {
                let slot_idx = 36 + (p.held_slot as usize % 9);
                let cur = p.inventory.slots[slot_idx];
                if !cur.is_empty() {
                    let drop_item = if drop_all || cur.count == 1 {
                        p.inventory.slots[slot_idx] = ItemStack::EMPTY;
                        cur
                    } else {
                        p.inventory.slots[slot_idx].count -= 1;
                        ItemStack { count: 1, ..cur }
                    };
                    Some(drop_item)
                } else {
                    None
                }
            } else {
                None
            };
            if let Some(it) = dropped {
                self.throw_item(&mut guard, entity_id, it, false);
                self.award_dropped(&mut guard, entity_id, &it);
                self.dropped(&mut guard, entity_id, &it);
                guard.survival_dirty = true;
            }
            return;
        }

        // Status 5: RELEASE_USE_ITEM
        if action.status == 5 {
            self.release_using(&mut guard, entity_id);
            return;
        }

        // ServerPlayerGameMode.handleBlockBreakAction (survival/adventure); status 255 is the
        // server's own completion of a delayed destroy.
        let mut confirmed = action.status == 255;
        if !confirmed {
            let Some(p) = guard.players.get(&entity_id) else { return };
            // Player.canInteractWithBlock(pos, 1.0)
            let eye = [p.x, p.y + crate::vanilla::player_move::dims(p).2, p.z];
            let at = [action.location.x as f64, action.location.y as f64, action.location.z as f64];
            let far: f64 = (0..3).map(|k| (at[k] - eye[k]).max(eye[k] - at[k] - 1.0).max(0.0).powi(2)).sum();
            let range = crate::vanilla::living::player_attribute(p, "block_interaction_range") + 1.0;
            let held = p.inventory.hotbar_slot(p.held_slot);
            let st = guard.world_for(dim).map_or(blocks::AIR, |w| w.get_block(action.location));
            let may = gamemode < 2 || gamemode == 2 && crate::vanilla::traits::allows(&held, "can_break", st);
            let may = may && guard.may_interact(entity_id, dim, action.location);
            if action.status == 0 && far < range * range && gamemode != 3 && !self.may_click(&mut guard, entity_id, Some(action.location)) {
                guard.undo_on_client(entity_id, action.location, 0, comp);
                ack(&mut guard, action.sequence);
                return;
            }
            let Some(p) = guard.players.get(&entity_id) else { return };
            if far >= range * range || !may && action.status == 0 {
                if far < range * range {
                    let _ = p.tx.try_send(encode_block_update(action.location, st as i32, comp));
                }
                ack(&mut guard, action.sequence);
                return;
            }
        }
        if !confirmed && matches!(gamemode, 0 | 2) && matches!(action.status, 0 | 1 | 2) {
            let lag = lag_compensation_tick();
            let loc = action.location;
            let cur = guard.world_for(dim).map(|w| w.get_block(loc)).unwrap_or(blocks::AIR);
            let progress = guard.players.get(&entity_id).map(|p| player_destroy_progress(&guard, p, cur)).unwrap_or(0.0);
            match action.status {
                0 => {
                    self.attack_block(&mut guard, entity_id, loc, cur, interner);
                    if !blocks::is_air(cur) && progress >= 1.0 {
                        confirmed = true; // insta mine
                    } else {
                        let stage = (progress * 10.0) as i32;
                        if let Some(p) = guard.players.get_mut(&entity_id) {
                            p.dig.destroying = Some((loc, lag));
                            p.dig.last_sent = stage;
                        }
                        guard.broadcast_near(dim, loc, 32.0, entity_id, encode_block_destruction(entity_id, loc, stage.clamp(0, 255) as u8, comp));
                        ack(&mut guard, action.sequence);
                        return;
                    }
                }
                2 => {
                    let started = guard.players.get(&entity_id).and_then(|p| p.dig.destroying).filter(|d| d.0 == loc);
                    if let Some((_, start)) = started {
                        if !blocks::is_air(cur) {
                            let f1 = progress * (lag - start + 1) as f32;
                            if f1 >= 0.7 {
                                if let Some(p) = guard.players.get_mut(&entity_id) {
                                    p.dig.destroying = None;
                                }
                                confirmed = true;
                            } else if let Some(p) = guard.players.get_mut(&entity_id) {
                                if p.dig.delayed.is_none() {
                                    p.dig.destroying = None;
                                    p.dig.delayed = Some((loc, start));
                                }
                            }
                        }
                    }
                    if !confirmed {
                        ack(&mut guard, action.sequence);
                        return;
                    }
                }
                _ => {
                    if let Some(p) = guard.players.get_mut(&entity_id) {
                        p.dig.destroying = None;
                    }
                    guard.broadcast_near(dim, loc, 32.0, entity_id, encode_block_destruction(entity_id, loc, 255, comp));
                    ack(&mut guard, action.sequence);
                    return;
                }
            }
        }
        let should_break = confirmed || (action.status == 0 && gamemode == 1);
        if should_break {
            self.player_break(&mut guard, entity_id, action.location, current_tick, interner);
        }
        if action.sequence >= 0 {
            ack(&mut guard, action.sequence);
        }
    }

    pub fn handle_place_block(
        &self,
        entity_id: i32,
        pkt: &UseItemOnPacket,
        _current_tick: u64,
        interner: &SectionInterner,
    ) {
        use crate::vanilla::interact::Click;
        let mut guard = self.inner.lock();
        let comp = self.compression;
        let Some((dim, eye, tx)) = guard.players.get(&entity_id).map(|p| (p.dimension, (p.x, p.y + if p.pose == 5 { 1.27 } else { 1.62 }, p.z), p.tx.clone())) else {
            return;
        };
        if let Some(p) = guard.players.get_mut(&entity_id) {
            p.pending.ack = p.pending.ack.max(pkt.sequence);
        }
        guard.acts(entity_id);
        let pos = pkt.location;
        // Player.canInteractWithBlock(pos, 1.0): distance from the eye to the block's box
        let range = guard.players.get(&entity_id).map_or(4.5, |p| crate::vanilla::living::player_attribute(p, "block_interaction_range")) + 1.0;
        let d = |v: f64, lo: i32| (lo as f64 - v).max(v - (lo as f64 + 1.0)).max(0.0);
        let d2 = d(eye.0, pos.x).powi(2) + d(eye.1, pos.y).powi(2) + d(eye.2, pos.z).powi(2);
        if d2 >= range * range {
            return;
        }
        let face = atomic_world::vredstone::Dir::ALL.get(pkt.face.clamp(0, 5) as usize).copied().unwrap_or(atomic_world::vredstone::Dir::Up);
        let click = Click {
            eid: entity_id,
            hand: pkt.hand as u8,
            dim,
            pos,
            face,
            loc: [pos.x as f64 + pkt.cursor_x as f64, pos.y as f64 + pkt.cursor_y as f64, pos.z as f64 + pkt.cursor_z as f64],
            inside: pkt.inside_block,
        };
        if pos.y <= dim.max_y() && guard.may_interact(entity_id, dim, pos) {
            let mut menu = |g: &mut TenantInner| self.open_block_menu(g, entity_id, pos);
            self.use_item_on(&mut guard, &click, interner, &mut menu);
        }
        // handleUseItemOn always resends the clicked block and its neighbour
        let rel = pos.offset_face(pkt.face);
        for p in [pos, rel] {
            let st = guard.world_for_mut(dim).get_block(p);
            let _ = tx.try_send(encode_block_update(p, st as i32, comp));
        }
    }

    /// `ServerGamePacketListenerImpl.handleUseItem`.
    pub fn handle_use_item(&self, entity_id: i32, hand: i32, rot: Option<(f32, f32)>, _current_tick: u64) {
        let mut guard = self.inner.lock();
        if let (Some(p), Some((yaw, pitch))) = (guard.players.get_mut(&entity_id), rot) {
            p.yaw = yaw;
            p.pitch = pitch;
        }
        guard.acts(entity_id);
        let interner = self.interner.clone();
        self.use_item(&mut guard, entity_id, (hand & 1) as u8, &interner);
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn spawn_projectile_locked(
        &self,
        guard: &mut TenantInner,
        shooter_id: i32,
        dim: Dimension,
        x: f64,
        y: f64,
        z: f64,
        vx: f64,
        vy: f64,
        vz: f64,
        damage: f32,
        kind: ProjectileKind,
    ) {
        let eid = self.alloc_entity_id();
        let uuid = Uuid::new_v4();
        let mut a = ArrowProjectile::new(dim, kind, [x, y, z], [vx, vy, vz], damage);
        a.entity_id = eid;
        a.uuid = uuid;
        a.shooter_id = shooter_id;
        // What flies by itself starts out the way its shooter looks.
        if kind.flies() && kind.power() > 0.0 {
            if let Some(m) = guard.mobs.iter().find(|m| m.entity_id == shooter_id) {
                (a.yaw, a.pitch) = (m.yaw, m.ai.as_ref().map_or(0.0, |x| x.pitch));
            }
        }
        guard.arrows.push(a);
    }

    pub fn handle_set_held_slot(&self, entity_id: i32, slot: u8) {
        let mut guard = self.inner.lock();
        if let Some(p) = guard.players.get_mut(&entity_id) {
            p.held_slot = slot % 9;
        }
    }

    pub fn handle_set_creative_slot(&self, entity_id: i32, slot: i16, item: ItemStack) {
        let mut guard = self.inner.lock();
        if let Some(p) = guard.players.get_mut(&entity_id) {
            // ServerGamePacketListenerImpl.handleSetCreativeModeSlot
            if p.gamemode != 1 || item.count > item.max_stack_size() && !item.is_empty() {
                return;
            }
            if (1..46).contains(&slot) {
                p.inventory.slots[slot as usize] = item;
                p.own.set_remote(slot as usize, item);
                guard.survival_dirty = true;
            } else if slot < 0 && !item.is_empty() {
                self.throw_item(&mut guard, entity_id, item, false);
                self.award_dropped(&mut guard, entity_id, &item);
            }
        }
    }

    /// Handle melee combat (`INTERACT` action=1 Attack) AND mob interaction (action=0 feeding/breeding/shearing).
    pub fn handle_interact(&self, attacker_eid: i32, pkt: &InteractPacket, interner: &SectionInterner) {
        let mut guard = self.inner.lock();
        guard.acts(attacker_eid);
        let is_dead = guard.players.get(&attacker_eid).is_none_or(|p| p.vitals.is_dead);
        if is_dead {
            return;
        }

        if self.scene_click(&mut guard, attacker_eid, pkt) {
            return;
        }

        if pkt.action == 0 || pkt.action == 2 {
            self.interact(&mut guard, attacker_eid, pkt, interner);
            return;
        }

        if pkt.action != 1 {
            return;
        }

        self.attack(&mut guard, attacker_eid, pkt.entity_id, interner);
    }

    /// Vanilla mob death: death event, loot (gated by `doMobLoot`), XP to the killing player,
    /// slime splitting and boss specials. `attacker` is `None` for `/kill` and environmental deaths.
    /// Handle `CLIENT_COMMAND (0x0B)`: action 0 = PerformRespawn!
    pub fn handle_client_command(&self, entity_id: i32, action: i32) {
        let mut guard = self.inner.lock();
        if action == 1 {
            self.send_stats(&mut guard, entity_id);
        }
        if action != 0 {
            return;
        }
        let interner = self.interner.clone();
        // Who died in hardcore can only look on from now on.
        let over = guard.settings.hardcore && guard.players.get(&entity_id).is_some_and(|p| p.vitals.is_dead && !p.won);
        self.respawn_player(&mut guard, entity_id, &interner);
        if over {
            self.set_gamemode(&mut guard, entity_id, 3);
            guard.gamerules.set(crate::vanilla::gamerules::rule::SPECTATORS_GENERATE_CHUNKS, 0);
            guard.survival_dirty = true;
        }
    }

    /// `ExperienceOrb.awardWithDirection(level, pos, ZERO, amount)`: split into vanilla orb
    /// denominations, merging into a nearby same-value orb when the id lottery allows.
    pub(crate) fn award_xp_locked(&self, guard: &mut TenantInner, dim: Dimension, pos: (f64, f64, f64), mut amount: i32) {
        let mut salt = 0u64;
        while amount > 0 {
            let value = crate::vanilla::entity_tick::xp_orb_value(amount);
            amount -= value;
            salt += 1;
            let seed = (guard.meta.world_age as u64).wrapping_mul(0x9E37) ^ salt ^ ((pos.0.to_bits() ^ pos.2.to_bits()) << 3);
            let lottery = (rnd_unit(seed) * 40.0) as i32;
            let query = atomic_world::physics::Aabb { min: [pos.0 - 0.5, pos.1 - 0.5, pos.2 - 0.5], max: [pos.0 + 0.5, pos.1 + 0.5, pos.2 + 0.5] };
            if let Some(o) = guard.xp_orbs.iter_mut().find(|o| {
                o.dimension == dim
                    && o.value == value
                    && (o.entity_id - lottery) % 40 == 0
                    && atomic_world::physics::Aabb::of_entity(o.x, o.y, o.z, 0.5, 0.5).intersects(&query)
            }) {
                o.count += 1;
                o.age = 0;
                continue;
            }
            let eid = self.alloc_entity_id();
            let uuid = Uuid::new_v4();
            let r = |k: u64| rnd_unit(seed ^ (k << 40) ^ eid as u64);
            let v = ((r(1) * 0.2 - 0.1) * 2.0, r(2) * 0.2 * 2.0, (r(3) * 0.2 - 0.1) * 2.0);
            guard.xp_orbs.push(crate::mob_ai::ExperienceOrbEntity {
                no_gravity: false, fall_distance: 0.0,
                entity_id: eid,
                uuid,
                dimension: dim,
                x: pos.0,
                y: pos.1,
                z: pos.2,
                vx: v.0,
                vy: v.1,
                vz: v.2,
                value,
                count: 1,
                age: 0,
                health: 5,
                fire: 0,
                tick_count: 0,
                on_ground: false,
                following: None,
            });
        }
    }

    /// `BlockEntity.setChanged`: refresh the container's comparator output signal and notify
    /// comparators reading it (`updateNeighbourForOutputSignal`).
    pub(crate) fn block_entity_changed_locked(&self, g: &mut TenantInner, dim: Dimension, pos: BlockPos, interner: &SectionInterner) {
        if let Some((q, _)) = crate::vanilla::menus::chest_partner(g, dim, pos) {
            // Both halves show how full the whole chest is.
            let sig = self.container_fullness(g, dim, pos);
            let tick = g.meta.world_age.max(0) as u64;
            for p in [pos, q] {
                let ev = g.world_for_mut(dim).update_container_signal(p, sig, tick, interner);
                self.broadcast_world_events_locked(g, dim, ev);
            }
            return;
        }
        let sig = self.container_fullness(g, dim, pos);
        let tick = g.meta.world_age.max(0) as u64;
        let ev = g.world_for_mut(dim).update_container_signal(pos, sig, tick, interner);
        self.broadcast_world_events_locked(g, dim, ev);
    }

    /// Add a `FallingBlockEntity` (data field = block state id).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn spawn_falling_block_locked(
        &self,
        guard: &mut TenantInner,
        dim: Dimension,
        pos: (f64, f64, f64),
        vel: (f64, f64, f64),
        state: u16,
        drop_item: bool,
        fixed: Option<(i32, Uuid)>,
    ) -> i32 {
        let (eid, uuid) = fixed.unwrap_or_else(|| (self.alloc_entity_id(), Uuid::new_v4()));
        guard.falling_blocks.push(crate::mob_ai::FallingBlockEntity { no_gravity: false, fall_distance: 0.0,
            entity_id: eid,
            uuid,
            dimension: dim,
            x: pos.0,
            y: pos.1,
            z: pos.2,
            vx: vel.0,
            vy: vel.1,
            vz: vel.2,
            state,
            time: 0,
            on_ground: false,
            drop_item,
        });
        eid
    }

    fn tick_falling_blocks_locked(&self, guard: &mut TenantInner, now_tick: u64, interner: &SectionInterner) {
        use crate::vanilla::entity_tick::{tick_falling_block, FallOutcome};
        let (mut outcomes, mut landed, mut flying) = (Vec::new(), Vec::new(), Vec::new());
        {
            let TenantInner { falling_blocks, worlds, .. } = &mut *guard;
            let mut i = 0;
            while i < falling_blocks.len() {
                let Some(w) = worlds.get(falling_blocks[i].dimension) else {
                    i += 1;
                    continue;
                };
                let fb = &mut falling_blocks[i];
                let before = (fb.x, fb.y, fb.z);
                let out = tick_falling_block(w, fb);
                let moved = (fb.x, fb.y, fb.z) != before;
                let info = (fb.dimension, fb.x, fb.y, fb.z, fb.state, fb.drop_item);
                if fb.on_ground || matches!(out, FallOutcome::Land(_) | FallOutcome::Drop) {
                    landed.push((fb.dimension, fb.entity_id, [fb.x, fb.y, fb.z]));
                } else if moved {
                    flying.push((fb.dimension, fb.entity_id, [before.0, before.1, before.2], [fb.x, fb.y, fb.z]));
                }
                match out {
                    FallOutcome::Falling => {
                        if moved {
                            outcomes.push((info, FallOutcome::Falling));
                        }
                        i += 1;
                    }
                    other => {
                        falling_blocks.swap_remove(i);
                        outcomes.push((info, other));
                    }
                }
            }
        }
        for (dim, id, from, at) in flying {
            self.touch_blocks(guard, id, dim, from, at, (0.98f32 as f64, 0.98f32 as f64), false);
        }
        for (dim, id, at) in landed {
            let below = guard.world_for_mut(dim).get_block(crate::vanilla::sculk::block_of([at[0], at[1] - 0.2, at[2]]));
            guard.game_event(dim, Event::HitGround, at, id, below);
        }
        for ((dim, x, y, z, state, drop_item), out) in outcomes {
            match out {
                FallOutcome::Falling | FallOutcome::Discard => {}
                FallOutcome::Land(pos) => {
                    if let Some(ev) = guard.world_for_mut(dim).set_block_with_events(pos, state, now_tick, interner).map(|(_, ev)| ev) {
                        self.broadcast_world_events_locked(guard, dim, ev);
                    }
                    guard.block_changed(dim, pos);
                }
                FallOutcome::Drop => {
                    if drop_item && guard.rules(dim).get_bool(crate::vanilla::gamerules::rule::DO_ENTITY_DROPS) {
                        let item = atomic_data::block_def_for_state(state).name;
                        if let Some(id) = atomic_data::item_id_by_name(item) {
                            self.spawn_dropped_item_locked(guard, dim, ItemStack::new(id as i32, 1), x, y, z);
                        }
                    }
                }
            }
        }
    }

    fn tick_xp_orbs_locked(&self, guard: &mut TenantInner, runs_normally: bool) {
        use crate::vanilla::entity_tick::{tick_xp_orb, OrbPlayer};
        let comp = self.compression;
        let players: Vec<OrbPlayer> = guard
            .players
            .values()
            .map(|p| OrbPlayer {
                eid: p.entity_id,
                dim: p.dimension,
                pos: [p.x, p.y, p.z],
                eye: if p.pose == 5 { 1.27f32 as f64 } else { 1.62f32 as f64 },
                active: !p.vitals.is_dead && p.gamemode != 3,
            })
            .collect();
        if runs_normally {
            let mut from: Vec<[f64; 3]> = Vec::with_capacity(guard.xp_orbs.len());
            let TenantInner { xp_orbs, worlds, .. } = &mut *guard;
            let mut i = 0;
            while i < xp_orbs.len() {
                let Some(w) = worlds.get(xp_orbs[i].dimension) else {
                    from.push([xp_orbs[i].x, xp_orbs[i].y, xp_orbs[i].z]);
                    i += 1;
                    continue;
                };
                let o = &mut xp_orbs[i];
                from.push([o.x, o.y, o.z]);
                if tick_xp_orb(w, o, &players) {
                    o.count = 0;
                }
                i += 1;
            }
            for i in 0..guard.xp_orbs.len() {
                if guard.xp_orbs[i].count > 0 && !self.orb_suffers(guard, i, from.get(i).copied().unwrap_or_default()) {
                    guard.xp_orbs[i].count = 0;
                }
            }
            crate::vanilla::lying::merge_orbs(&mut guard.xp_orbs);
            guard.xp_orbs.retain(|o| o.count > 0);
        }
        // Player.aiStep -> touch(entity) -> ExperienceOrb.playerTouch
        for pl in &players {
            if !pl.active {
                continue;
            }
            let reach = atomic_world::physics::Aabb::of_entity(pl.pos[0], pl.pos[1], pl.pos[2], 0.6, 1.8);
            let reach = atomic_world::physics::Aabb {
                min: [reach.min[0] - 1.0, reach.min[1] - 0.5, reach.min[2] - 1.0],
                max: [reach.max[0] + 1.0, reach.max[1] + 0.5, reach.max[2] + 1.0],
            };
            let mut i = 0;
            while i < guard.xp_orbs.len() {
                let o = &guard.xp_orbs[i];
                let obb = atomic_world::physics::Aabb::of_entity(o.x, o.y, o.z, 0.5, 0.5);
                if o.dimension != pl.dim || !reach.intersects(&obb) {
                    i += 1;
                    continue;
                }
                let (oeid, value) = (o.entity_id, o.value);
                let Some(p) = guard.players.get_mut(&pl.eid) else { break };
                if p.vitals.take_xp_delay != 0 {
                    break;
                }
                p.vitals.take_xp_delay = 2;
                let left = self.mend(guard, pl.eid, value);
                if let Some(p) = guard.players.get_mut(&pl.eid).filter(|_| left > 0) {
                    p.vitals.give_experience_points(left);
                }
                guard.survival_dirty = true;
                guard.to_watchers(oeid, encode_take_item_entity(oeid, pl.eid, 1, comp));
                let o = &mut guard.xp_orbs[i];
                o.count -= 1;
                if o.count <= 0 {
                    guard.xp_orbs.swap_remove(i);
                } else {
                    i += 1;
                }
            }
        }
    }

    /// `ServerboundChunkBatchReceivedPacket`
    pub fn handle_chunk_batch_received(&self, entity_id: i32, desired: f32) {
        if let Some(p) = self.inner.lock().players.get_mut(&entity_id) {
            p.chunk_sender.on_batch_received(desired);
        }
    }

    pub fn handle_player_command(&self, entity_id: i32, action: i32, jump_boost: i32) {
        let mut guard = self.inner.lock();
        if let Some(p) = guard.players.get_mut(&entity_id) {
            match action {
                // STOP_SLEEPING
                0 => {
                    let interner = self.interner.clone();
                    self.wake_up(&mut guard, entity_id, false, true, &interner);
                    return;
                }
                1 | 2 => (p.vitals.is_sprinting, p.moves.watch.sprints_on) = (action == 1, false),
                // START_RIDING_JUMP
                3 => return self.rides_jump(&mut guard, entity_id, jump_boost),
                6 => {
                    // START_FALL_FLYING
                    let wet = guard.players.contains_key(&entity_id) && self.water_contact(&guard, entity_id).0;
                    if let Some(p) = guard.players.get_mut(&entity_id) {
                        p.is_gliding = !wet && (p.is_gliding || crate::vanilla::gliding::can_glide(p));
                    }
                }
                _ => {}
            }
        }
    }

    pub fn handle_player_input(&self, entity_id: i32, flags: u8) {
        let mut guard = self.inner.lock();
        if let Some(p) = guard.players.get_mut(&entity_id) {
            let sneak = (flags & 0x20) != 0;
            p.vitals.is_sneaking = sneak;
            if std::mem::replace(&mut p.input, flags) != flags {
                self.pressed(&mut guard, entity_id, flags);
            }
        }
    }

    pub fn handle_chat(&self, entity_id: i32, msg: &str, sent: i64, salt: i64) {
        let mut guard = self.inner.lock();
        let Some((username, uuid)) = guard.players.get(&entity_id).map(|p| (p.username.clone(), p.uuid)) else {
            return;
        };
        // `StringUtil.isAllowedChatCharacter`
        if msg.chars().any(|c| c == '\u{a7}' || c < ' ' || c == '\u{7f}') {
            let p = &guard.players[&entity_id];
            return self.disconnect_player(p, &Text::tr("multiplayer.disconnect.illegal_characters", vec![]));
        }
        if guard.players[&entity_id].client.chat == 2 {
            let no = Text::tr("chat.disabled.options", vec![]).color("red");
            let _ = guard.players[&entity_id].tx.try_send(encode_system_chat_text(&no, false, self.compression));
            return;
        }
        let Some((msg, hidden)) = self.may_chat(&mut guard, entity_id, msg) else { return };
        let msg = msg.as_str();
        self.chatted(&mut guard, entity_id, msg, hidden);
        let guard = &mut *guard;
        if self.home.as_ref().is_none_or(|home| home.instance().log_chat) {
            tracing::info!(instance = self.whereabouts(), "<{username}> {}", one_line(msg));
        }
        guard.push_log("CHAT", format!("<{username}> {msg}"));
        if hidden {
            return;
        }
        let line = guard.players.get(&entity_id).and_then(|p| self.chat_line(guard, p, msg));
        if let Some(line) = line {
            let line = encode_system_chat_text(&line, false, self.compression);
            for p in guard.players.values().filter(|p| p.client.chat == 0) {
                let _ = p.tx.try_send(line.clone());
            }
            return;
        }
        let name = guard.players.get(&entity_id).and_then(|p| self.decorated_name(p)).unwrap_or(Text::lit(username));
        for p in guard.players.values_mut().filter(|p| p.client.chat == 0) {
            if p.secure_chat {
                // The format is that of vanilla since they came. It looks the same, but comes from the server.
                let _ = p.tx.try_send(encode_disguised_chat(&Text::lit(msg), 0, &name, self.compression));
                continue;
            }
            let _ = p.tx.try_send(encode_player_chat(p.chat_index, uuid, msg, (sent, salt), 0, &name, self.compression));
            p.chat_index += 1;
        }
    }

    /// Tenant-scoped survival & admin slash commands.
    pub fn handle_command(
        &self,
        entity_id: i32,
        cmd_line: &str,
        interner: &SectionInterner,
    ) {
        if cmd_line.trim().is_empty() {
            return;
        }
        let _wait = atomic_world::source::Live::pause();
        let guard = &mut *self.inner.lock();
        // Before it runs, so that a command that brings the server down is in the log as well.
        if self.home.as_ref().is_none_or(|home| home.instance().log_commands)
            && let Some(p) = guard.players.get(&entity_id)
        {
            let known = guard.plugins.as_ref().and_then(|c| crate::commands::typed::secret(&c.commands, cmd_line));
            let line = known.map_or_else(|| one_line(cmd_line).to_string(), |secret| format!("{secret} ***"));
            tracing::info!(instance = self.whereabouts(), "{} issued server command: /{line}", p.username);
        }
        guard.exec_source = None;
        guard.pending_dim_teleports.clear();
        guard.pending_dim_looks.clear();
        self.run_line(guard, entity_id, cmd_line, interner);
        guard.exec_source = None;
    }

    /// `Commands.performCommand`
    pub(crate) fn run_line(&self, guard: &mut TenantInner, src: i32, line: &str, interner: &SectionInterner) {
        let block = src == crate::vanilla::command_blocks::BLOCK;
        guard.outcome = (false, 0);
        if !block && (!self.may_command(guard, src, line) || self.typed_command(guard, src, line)) {
            return;
        }
        if !block && guard.locked() {
            let msg = crate::vanilla::commands::syntax_error(Text::tr("command.unknown.command", vec![]), line.trim(), 0);
            return self.cmd_failure(guard, src, msg);
        }
        let root = line.split(' ').next().unwrap_or("").trim_start_matches("minecraft:");
        // Where there are ranks, somebody may have one command of operators and not another.
        let op = block || if guard.home.is_some() { guard.allows_command(src, root) } else { guard.allows(src, "") };
        if let Some((what, at)) = crate::vanilla::brigadier::check(line, op) {
            let msg = match at {
                Some(at) => crate::vanilla::commands::syntax_error(what, line, at),
                None => what,
            };
            return self.cmd_failure(guard, src, msg);
        }
        guard.outcome = (false, 0);
        // This may run in the middle of a function that made a plugin do something.
        let before = std::mem::replace(&mut guard.flow, crate::vanilla::functions::Flow::of_line());
        let known = self.vanilla_command(guard, src, line, interner);
        if known {
            let ok = guard.outcome.0;
            if let Some(s) = guard.speaker.as_mut().filter(|_| ok && !crate::vanilla::cmd_execute::counts_itself(line)) {
                s.runs += 1;
            }
            self.moves_on(guard);
            if guard.flow.waits() {
                self.run_queue(guard, src, interner);
            }
        }
        guard.flow = before;
        if known {
            return;
        }
        // Vanilla `CommandSyntaxException` for an unknown root literal; Brigadier leaves the cursor at 0
        // when no root literal matched.
        let msg = crate::vanilla::commands::syntax_error(Text::tr("command.unknown.command", vec![]), line.trim(), 0);
        self.cmd_failure(guard, src, msg);
    }

    /// Execute ONE 50ms survival simulation tick for this active tenant with exact per-subsystem timing!
    pub fn tick(
        &self,
        global_tick: u64,
        hibernate_grace_ticks: u64,
        interner: &SectionInterner,
        wire_cache: &SharedChunkWireCache,
        profile: bool,
    ) -> TenantTickResult {
        let _live = atomic_world::source::Live::enter();
        let lock_start = profile.then(Instant::now);
        let mut guard = self.inner.lock();
        let mut timings = SubsystemTimings { lock_wait_ns: profile_elapsed(lock_start), ..Default::default() };
        let mut chunk_jobs = Vec::new();
        self.last_active_tick.store(global_tick, Ordering::Relaxed);
        let plugins = profile.then(Instant::now);
        self.tick_plugins(&mut guard);
        self.tick_edits(&mut guard);
        timings.plugins_ns += profile_elapsed(plugins);
        self.clear_out(&guard);
        {
            let g = &*guard;
            // Worlds beside the first one only keep their working data while somebody is there.
            let used = |w: &&TenantWorld| w.dimension.world.is_first() || g.players.values().any(|p| p.dimension == w.dimension);
            g.worlds.all().filter(used).for_each(|w| w.source.touch());
            let g = &mut *guard;
            for p in g.players.values() {
                if let Some(r) = g.worlds.realm_mut(p.dimension.world) {
                    r.touched = true;
                }
            }
        }

        if guard.players.is_empty() {
            if self.pinned_hot.load(Ordering::Relaxed) {
                return TenantTickResult {
                    should_hibernate: false,
                    dirty_deltas: Vec::new(),
                    dirty_sections: Vec::new(),
                    meta_snapshot: None,
                    access: None,
                    timings,
                };
            }
            let plugins = guard.plugins.as_ref().is_some_and(|c| c.busy());
            if self.joining.load(Ordering::Relaxed) > 0 || guard.edits.busy() || plugins {
                guard.empty_since_tick = None;
            }
            let since = *guard.empty_since_tick.get_or_insert(global_tick);
            // Nobody comes back to an Instance that closes.
            let closes = self.home.as_ref().is_some_and(|home| home.closing.load(Ordering::Relaxed)) && self.joining.load(Ordering::Relaxed) == 0;
            if global_tick.saturating_sub(since) >= hibernate_grace_ticks || closes {
                self.retire_plugins(&mut guard);
                let deltas = guard.worlds.first.take_dirty_deltas();
                let sections = guard.worlds.first.take_dirty_sections();
                let meta = guard.meta.clone();
                if guard.survival_dirty || guard.saved_running || guard.is_running() || guard.worlds.more.iter().any(|r| r.left_out > 0) {
                    self.queue_save(&mut guard);
                }
                let access = guard.take_access();
                return TenantTickResult {
                    should_hibernate: true,
                    dirty_deltas: deltas,
                    dirty_sections: sections,
                    meta_snapshot: Some(meta),
                    access,
                    timings,
                };
            }
            return TenantTickResult {
                should_hibernate: false,
                dirty_deltas: Vec::new(),
                    dirty_sections: Vec::new(),
                meta_snapshot: None,
                access: None,
                timings,
            };
        }

        let comp = self.compression;

        if global_tick % 200 == (self.tenant_hash % 200) {
            self.keep_alive(&mut guard, global_tick as i64);
        }
        if guard.state.idle_timeout > 0 {
            self.kick_idle(&mut guard);
        }
        if global_tick % 600 == (self.tenant_hash % 600) {
            self.send_latencies(&guard);
        }

        // Tenant-scoped vanilla tick rate: run `rate/20` simulation ticks per 50 ms global tick
        // (exactly 1 at the default rate). Players always tick; world elements only when
        // `runsNormally()` (not frozen, or stepping), mirroring vanilla `TickRateManager`.
        let outer_global_tick = global_tick;
        let n_runs = guard.tick_rate.runs_for_global_tick();
        for _run in 0..n_runs {
        let runs_normally = guard.tick_rate.begin_run();
        let server_tick = guard.tick_rate.server_ticks;
        self.new_datapacks(&mut guard);
        if runs_normally {
            self.tick_functions(&mut guard, interner);
        }
        crate::vanilla::block_entities::find_ticking(&mut guard);
        // ServerGamePacketListenerImpl.tick -> PlayerChunkSender.sendNextChunks (every server tick)
        let chunk_prepare = profile.then(Instant::now);
        {
            let mut fresh = crate::vanilla::block_entities::bring_running(&mut guard);
            fresh.retain(|(dim, c)| !guard.populated.has(*dim, *c));
            // Spectators may have to do with what others have seen, and with what comes from a file.
            let bound: Vec<i32> = guard
                .players
                .values()
                .filter(|p| p.gamemode == 3 && !guard.rules(p.dimension).get_bool(crate::vanilla::gamerules::rule::SPECTATORS_GENERATE_CHUNKS))
                .map(|p| p.entity_id)
                .collect();
            let TenantInner { players, worlds, populated, .. } = &mut *guard;
            for p in players.values_mut() {
                if p.chunk_sender.pending.is_empty() && p.chunk_sender.waiting.is_empty() {
                    continue;
                }
                let Some(w) = worlds.existing_mut(p.dimension) else { continue };
                let (dim, all, source) = (p.dimension, !bound.contains(&p.entity_id), w.source.clone());
                p.chunk_sender.poll_generation(p.center_chunk, p.view_distance, w, |c| all || populated.has(dim, c) || source.in_map(c));
                let Some(batch) = p.chunk_sender.next_batch(p.center_chunk) else { continue };
                fresh.extend(batch.iter().filter(|c| !populated.has(p.dimension, **c)).map(|c| (p.dimension, *c)));
                batch.iter().for_each(|c| w.find_devices(*c));
                chunk_jobs.push((p.entity_id, p.chunk_sender.epoch, batch));
            }
            if !guard.unpopulated.is_empty() && global_tick % 5 == 0 {
                let mut l = std::mem::take(&mut guard.unpopulated);
                l.retain(|(dim, c)| guard.world_for(*dim).is_some_and(|w| w.running.get(c) == Some(&true)) || guard.players.values().any(|p| p.dimension == *dim && p.loaded_chunks.contains(c)));
                fresh.extend(l);
            }
            for (dim, c) in fresh {
                self.first_visit(&mut guard, dim, c);
            }
        }
        timings.chunk_prepare_ns += profile_elapsed(chunk_prepare);
        let environment = profile.then(Instant::now);
        let timer = profile.then(Instant::now);
        let worlds: Vec<World> = guard.world_list().filter(|w| guard.goes_on(*w)).collect();
        let features = guard.features();
        for world in &worlds {
            let dim = world.dimension(DimensionKind::Overworld);
            if runs_normally && features.weather {
                self.tick_weather(&mut guard, dim);
            }
            self.tick_night_skip(&mut guard, dim, interner);
        }
        if runs_normally {
            guard.meta.world_age += 1;
            self.game_time.store(guard.meta.world_age.max(0) as u64, Ordering::Relaxed);
            self.tick_timers(&mut guard, interner);
        }
        for world in worlds {
            if !features.time_cycle {
                // Clients know that the sun stands still since they came.
                break;
            }
            let dim = world.dimension(DimensionKind::Overworld);
            let daylight = guard.rules(dim).get_bool(crate::vanilla::gamerules::rule::DO_DAYLIGHT_CYCLE);
            if runs_normally && daylight {
                *guard.day_time_mut(dim) += 1; // vanilla dayTime is unbounded
            }
            if server_tick % 20 == 0 {
                let tpkt = encode_update_time(guard.meta.world_age, guard.day_time(dim), daylight, comp);
                for p in guard.players.values().filter(|p| p.dimension.world == world) {
                    let _ = p.tx.try_send(tpkt.clone());
                }
            }
        }
        self.tick_sleepers(&mut guard, interner);
        timings.env_weather_ns += profile_elapsed(timer);
        // World clock for everything below: vanilla game time (frozen while the world is frozen).
        let global_tick: u64 = guard.meta.world_age.max(0) as u64;

        self.tell_shoved(&mut guard);
        if runs_normally {
        // 1. Scheduled block and fluid ticks across active dimensions
        let timer = profile.then(Instant::now);
        self.refresh_level_env_locked(&mut guard);
        for dim in guard.dimensions() {
            if global_tick % 5 == 0 && guard.world_for(dim).is_some_and(|w| w.holds()) {
                for r in guard.world_for_mut(dim).go_on(global_tick) {
                    guard.block_entities.go_on(dim, r);
                }
            }
            let has_ticks = guard
                .world_for(dim)
                .map(|w| w.scheduled_tick_count() > 0)
                .unwrap_or(false);
            if has_ticks {
                let ev = guard
                    .world_for_mut(dim)
                    .process_due_ticks(global_tick, interner);
                timings.fluids_ns += ev.fluids_ns;
                timings.redstone_ns += ev.redstone_ns;
                self.broadcast_world_events_locked(&mut guard, dim, ev);
            }
        }
        timings.env_scheduled_ns += profile_elapsed(timer);

        // 1b. Random ticks (ServerLevel.tickChunk) near players
        let timer = profile.then(Instant::now);
        for dim in guard.dimensions() {
            let tick_speed = guard.rules(dim).get_int(crate::vanilla::gamerules::rule::RANDOM_TICK_SPEED).max(0) as u32;
            if tick_speed > 0 {
                let anchors: Vec<BlockPos> = guard
                    .players
                    .values()
                    .filter(|p| p.dimension == dim)
                    .map(|p| BlockPos::new(p.x.floor() as i32, p.y.floor() as i32, p.z.floor() as i32))
                    .collect();
                if !anchors.is_empty() || guard.world_for(dim).is_some_and(|w| w.running.values().any(|r| *r)) {
                    let sim = guard.view_distance(dim).clamp(2, 10);
                    let ev = guard.world_for_mut(dim).process_random_ticks(global_tick, &anchors, sim, tick_speed, interner);
                    self.broadcast_world_events_locked(&mut guard, dim, ev);
                }
            }
        }
        timings.env_random_ns += profile_elapsed(timer);

        let timer = profile.then(Instant::now);
        for world in guard.world_list().filter(|_| features.weather) {
            self.tick_sky(&mut guard, world.dimension(DimensionKind::Overworld), interner);
        }
        timings.env_sky_ns += profile_elapsed(timer);
        // ServerChunkCache.tick: changes up to here go out before entities move.
        let timer = profile.then(Instant::now);
        self.flush_blocks(&mut guard);
        timings.env_flush_ns += profile_elapsed(timer);
        let timer = profile.then(Instant::now);
        if features.combat {
            self.tick_border(&mut guard);
        }
        timings.env_border_ns += profile_elapsed(timer);
        let timer = profile.then(Instant::now);
        if features.mob_ai {
            self.tick_spawning(&mut guard, global_tick);
        }
        timings.env_spawning_ns += profile_elapsed(timer);
        let timer = profile.then(Instant::now);
        for world in guard.world_list().filter(|_| features.mob_ai) {
            self.tick_visitors(&mut guard, world.dimension(DimensionKind::Overworld));
        }
        timings.env_visitors_ns += profile_elapsed(timer);
        let timer = profile.then(Instant::now);
        if features.mob_ai {
            self.tick_raids(&mut guard, interner);
        }
        timings.env_raids_ns += profile_elapsed(timer);
        let timer = profile.then(Instant::now);
        for world in guard.world_list() {
            self.tick_fight(&mut guard, world.dimension(DimensionKind::TheEnd), interner);
        }
        timings.env_fight_ns += profile_elapsed(timer);

        let timer = profile.then(Instant::now);
        self.tick_campfires(&mut guard, interner);
        timings.env_campfires_ns += profile_elapsed(timer);
        let timer = profile.then(Instant::now);
        self.tick_mob_effects(&mut guard);
        timings.env_effects_ns += profile_elapsed(timer);

        } else {
            let timer = profile.then(Instant::now);
            self.flush_blocks(&mut guard);
            timings.env_flush_ns += profile_elapsed(timer);
        } // end runs_normally (sections 1-2)
        timings.environment_ns += profile_elapsed(environment);
        if features.mob_ai {
            self.tick_omens(&mut guard);
        }
        // Neither what players use nor how they fly stands still when the world does.
        self.tick_using(&mut guard, interner);
        self.tick_gliding(&mut guard);

        // 3. Survival Player Vitals + Status Effects Sync + Mining Crack Stage Progress
        // Players are never tick-frozen in vanilla, so this runs on every simulation run.
        {
            let t0 = Instant::now();
            let player_ids: Vec<i32> = guard.players.keys().copied().collect();
            let mut env_hits: Vec<(i32, f32, i32)> = Vec::new();
            let mut dig_checks: Vec<i32> = Vec::new();
            if !runs_normally {
                guard.players.values_mut().for_each(|p| p.pushed = [0.0; 2]);
            }
            for eid in player_ids {
                let Some((dim, x, y, z, gm)) = guard
                    .players
                    .get(&eid)
                    .map(|p| (p.dimension, p.x, p.y, p.z, p.gamemode))
                else {
                    continue;
                };
                let diff = guard.difficulty(dim);
                let hunger = guard.hunger(dim);
                let natural_regen = guard.rules(dim).get_bool(crate::vanilla::gamerules::rule::NATURAL_REGENERATION);
                let at_eyes = |g: &TenantInner| {
                    let p = &g.players[&eid];
                    let y = y + crate::vanilla::player_move::dims(p).2;
                    g.world_for(dim).map_or(blocks::AIR, |w| w.get_block(BlockPos::new(x.floor() as i32, y.floor() as i32, z.floor() as i32)))
                };
                let (in_water, eyes) = self.water_contact(&guard, eid);
                let in_lava = guard.world_for(dim).is_some_and(|w| {
                    let b = crate::vanilla::player_move::bb(&guard.players[&eid]);
                    atomic_world::physics::fluid_push(w, &b, &mut [0.0; 3], false, 0.0, false, true).touching
                });
                if let Some(p) = guard.players.get_mut(&eid) {
                    p.moves.contact = [in_water, eyes, in_lava];
                }
                let eye_in_water = eyes && !blocks::is_bubble_column(at_eyes(&guard));
                let in_wall = features.combat && self.player_in_wall(&guard, &guard.players[&eid]);
                let void_y = dim.min_y() as f64 - 64.0;

                if let Some(p) = guard.players.get_mut(&eid) {
                    if y < void_y {
                        env_hits.push((eid, 4.0, damage_type_id::OUT_OF_WORLD));
                    }
                    if in_wall && !p.vitals.is_dead {
                        env_hits.push((eid, 1.0, crate::vanilla::living::damage_id("in_wall")));
                    }
                    crate::vanilla::stats::tick(p);
                    p.warned.tick();
                    p.client_wait = if p.won { p.client_wait.max(1) } else { p.client_wait.saturating_sub(1) };
                    // Vanilla player tick (ServerPlayer.tick / baseTick / tickEffects / FoodData).
                    let max_health = crate::vanilla::living::player_max_health(p);
                    let absorbing = !p.attributes.is_empty() || p.vitals.effects.has(crate::combat::effect_id::ABSORPTION);
                    let max_absorption = if absorbing { crate::vanilla::living::player_attribute(p, "max_absorption") as f32 } else { 0.0 };
                    let holds_breath = eye_in_water && {
                        let roll = crate::mob::Rng(global_tick.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ eid as u64).f64();
                        crate::vanilla::enchants::holds_breath(crate::vanilla::living::player_attribute(p, "oxygen_bonus"), roll)
                    };
                    let env = crate::vanilla::living::TickEnv {
                        holds_breath,
                        max_absorption,
                        difficulty: diff,
                        hunger,
                        natural_regen,
                        max_health,
                        eye_in_water,
                        in_water,
                        in_lava,
                        invulnerable: gm == 1 || gm == 3,
                    };
                    for (dmg, dtype) in crate::vanilla::living::tick_player(&mut p.vitals, &env) {
                        env_hits.push((eid, dmg, dtype));
                    }
                    // ServerPlayerGameMode.tick: dig progress / delayed destroy (lag-compensated)
                    if p.dig.delayed.is_some() || p.dig.destroying.is_some() {
                        dig_checks.push(eid);
                    }
                    // Flush status effect sync packets (UPDATE_MOB_EFFECT / REMOVE_MOB_EFFECT)
                    for ev in p.vitals.effects.take_sync_events() {
                        let _ = p.tx.try_send(ev.packet(eid, comp));
                    }
                }
            }
            // ServerPlayerGameMode.tick: crack stage updates and delayed-destroy completion
            let lag = lag_compensation_tick();
            for eid in dig_checks {
                let Some((dim, dig)) = guard.players.get(&eid).map(|p| (p.dimension, p.dig)) else { continue };
                let (pos, start, delayed) = match (dig.delayed, dig.destroying) {
                    (Some((p, t)), _) => (p, t, true),
                    (None, Some((p, t))) => (p, t, false),
                    _ => continue,
                };
                let st = guard.world_for(dim).map(|w| w.get_block(pos)).unwrap_or(blocks::AIR);
                if blocks::is_air(st) {
                    if let Some(p) = guard.players.get_mut(&eid) {
                        if delayed {
                            p.dig.delayed = None;
                        } else {
                            p.dig.destroying = None;
                            p.dig.last_sent = -1;
                        }
                    }
                    if !delayed {
                        guard.broadcast_near(dim, pos, 32.0, eid, encode_block_destruction(eid, pos, 255, comp));
                    }
                    continue;
                }
                let progress = guard.players.get(&eid).map(|p| player_destroy_progress(&guard, p, st)).unwrap_or(0.0);
                let f = progress * (lag - start + 1) as f32;
                let stage = (f * 10.0) as i32;
                let changed = guard.players.get_mut(&eid).map(|p| {
                    let c = p.dig.last_sent != stage;
                    p.dig.last_sent = stage;
                    c
                });
                if changed == Some(true) {
                    guard.broadcast_near(dim, pos, 32.0, eid, encode_block_destruction(eid, pos, stage.clamp(0, 255) as u8, comp));
                }
                if delayed && f >= 1.0 {
                    if let Some(p) = guard.players.get_mut(&eid) {
                        p.dig.delayed = None;
                    }
                    guard.pending_player_breaks.push((eid, pos));
                }
            }
            self.tick_deaths(&mut guard);
            for (eid, dmg, dtype) in env_hits {
                self.damage_player_locked(&mut guard, eid, dmg, dtype, None);
            }
            self.tick_player_moves(&mut guard);
            // ServerPlayer.tick: containerMenu.broadcastChanges()
            self.tick_maps(&mut guard);
            self.tick_compasses(&mut guard);
            self.tick_menus(&mut guard);
            timings.vitals_ns += t0.elapsed().as_nanos() as u64;
        }

        // DaylightDetectorBlockEntity.tick: every 20 game ticks
        if runs_normally && guard.meta.world_age.rem_euclid(20) == 0 {
            for dim in guard.dimensions() {
                let (darken, celestial) = sky_darken_and_angle(&guard, dim);
                let angle = (celestial * std::f64::consts::TAU) as f32;
                let has = guard.world_for(dim).is_some_and(|w| !w.daylight_detectors.is_empty());
                if has {
                    let now = guard.meta.world_age.max(0) as u64;
                    let ev = guard.world_for_mut(dim).redstone_action(now, interner, |w, cx| {
                        atomic_world::vredstone::update_daylight_detectors(w, cx, darken, angle)
                    });
                    self.broadcast_world_events_locked(&mut guard, dim, ev);
                }
            }
        }

        // 3b. Falling blocks
        if runs_normally && !guard.falling_blocks.is_empty() {
            self.tick_falling_blocks_locked(&mut guard, global_tick, interner);
        }

        if runs_normally && !guard.bells.is_empty() {
            self.tick_bells(&mut guard);
        }

        // 3c. Experience orbs: movement (world tick) and player absorption (player tick)
        if !guard.xp_orbs.is_empty() {
            self.tick_xp_orbs_locked(&mut guard, runs_normally);
        }

        if runs_normally {
        // 4. Primed TNT (PrimedTnt.tick: gravity, move, drag, fuse) & explosions
        if !guard.primed_tnts.is_empty() {
            let timer = profile.then(Instant::now);
            self.tick_primed_tnt(&mut guard, interner);
            timings.tnt_ns += profile_elapsed(timer);
        }

        // LivingEntity.baseTick: invulnerableTime counts down every tick for every mob (NoAI too).
        for m in guard.mobs.iter_mut().filter(|_| features.combat) {
            if m.invulnerable_ticks > 0 {
                m.invulnerable_ticks -= 1;
            }
        }
        // Entity.checkBelowWorld: living entities below minY - 64 take 4.0 out_of_world damage
        // per tick; everything else is discarded.
        {
            let below = |dim: Dimension, y: f64| y < (dim.min_y() - 64) as f64;
            let void_mobs: Vec<i32> = guard.mobs.iter().filter(|m| below(m.dimension, m.y)).map(|m| m.entity_id).collect();
            for eid in void_mobs {
                if let Some(i) = guard.mobs.iter().position(|m| m.entity_id == eid) {
                    let r = self.hurt_mob_at(&mut guard, i, 4.0, damage_type_id::OUT_OF_WORLD, &crate::vanilla::player_hurt::Blame::default());
                    if r.died {
                        self.kill_mob_locked(&mut guard, i, None, global_tick ^ eid as u64);
                    }
                }
            }
            guard.dropped_items.retain(|e| !below(e.dimension, e.y));
            guard.xp_orbs.retain(|e| !below(e.dimension, e.y));
            guard.falling_blocks.retain(|e| !below(e.dimension, e.y));
            guard.primed_tnts.retain(|e| !below(e.dimension, e.y));
            guard.vehicles.retain(|e| !below(e.dimension, e.y));
            guard.generic_entities.retain(|e| !below(e.dimension, e.y));
        }

        // 5. Mobs, then vehicles
        {
            let t0 = Instant::now();
            self.tick_mobs(&mut guard, global_tick, interner);
            self.tick_leashes(&mut guard);
            // Players tick with their connections, after the levels.
            let ids: Vec<i32> = guard.players.keys().copied().collect();
            for eid in ids {
                self.player_push(&mut guard, eid);
                if let Some(p) = guard.players.get_mut(&eid) {
                    let now = p.inventory.hotbar_slot(p.held_slot).item_id;
                    if now != p.last_main {
                        (p.last_main, p.last_attack_tick) = (now, global_tick);
                    }
                }
            }

            self.send_mob_changes(&mut guard, global_tick, interner);

            // 5a. Boats and minecarts (AbstractBoat.tick / OldMinecartBehavior)
            if !guard.vehicles.is_empty() {
                let mut veh_detectors: Vec<(Dimension, BlockPos)> = Vec::new();
                if !guard.vehicles.is_sorted_by_key(|v| v.entity_id) {
                    guard.vehicles.sort_by_key(|v| v.entity_id);
                }
                // Most are in Worlds nobody is in, or far away: those are not even looked up.
                let awake = |v: &&VehicleEntity| guard.world_for(v.dimension).is_none_or(|w| w.awake(v.x, v.z));
                let ids: Vec<i32> = guard.vehicles.iter().filter(awake).map(|v| v.entity_id).collect();
                guard.riding.crowd = crate::vanilla::minecart::Crowd::new(&guard, true);
                for id in ids {
                    let Some(vi) = crate::vanilla::minecart::place(&guard.vehicles, id) else { continue };
                    let vdim = guard.vehicles[vi].dimension;
                    let (x, z) = (guard.vehicles[vi].x, guard.vehicles[vi].z);
                    if guard.world_for(vdim).is_some_and(|w| !w.awake(x, z)) {
                        continue;
                    }
                    let boat = guard.vehicles[vi].kind == VehicleKind::Boat;
                    let ph = &mut guard.vehicles[vi].phys;
                    ph.hurt_time = (ph.hurt_time - 1).max(0);
                    ph.damage = (ph.damage - 1.0).max(0.0);
                    let mut step = crate::vanilla::vehicle::VehicleStep::default();
                    let from = [guard.vehicles[vi].x, guard.vehicles[vi].y, guard.vehicles[vi].z];
                    // A boat with a player at the oars is moved by that client (MOVE_VEHICLE).
                    if !boat || guard.driver(id).is_none() {
                        guard.world_for_mut(vdim);
                        let g = &mut *guard;
                        let around = if boat { Default::default() } else { self.around_cart(g, id) };
                        let Some(w) = g.worlds.get(vdim) else { continue };
                        let v = &mut g.vehicles[vi];
                        step = if boat { crate::vanilla::vehicle::tick_boat(w, v) } else { crate::vanilla::vehicle::tick_minecart(w, v, &around) };
                        veh_detectors.extend(step.detectors.iter().map(|p| (vdim, *p)));
                    }
                    self.vehicle_moved(&mut guard, id, from);
                    if boat && guard.vehicles.get(vi).is_some_and(|v| v.entity_id == id && (v.phys.paddles != [false; 2] || v.phys.strokes != [0.0; 2])) {
                        guard.world_for_mut(vdim);
                        let g = &mut *guard;
                        let w = g.worlds.get(vdim);
                        let v = &mut g.vehicles[vi];
                        let at = [v.x, v.y, v.z];
                        for (d, wet) in w.map(|w| crate::vanilla::vehicle::paddle(w, v)).unwrap_or_default() {
                            let sound = if wet { "entity.boat.paddle_water" } else { "entity.boat.paddle_land" };
                            let pitch = 0.8 + 0.4 * rnd_unit(global_tick ^ (id as u64) << 24) as f32;
                            guard.play_sound(vdim, (at[0] + d[0], at[1], at[2] + d[1]), sound, 6, 1.0, pitch, None, comp);
                        }
                    }
                    if step.eject {
                        self.eject_passengers(&mut guard, id);
                    }
                    if boat {
                        self.board_boat(&mut guard, id);
                    } else {
                        self.cart_ticked(&mut guard, id, &step, interner);
                    }
                    self.tick_passengers(&mut guard, id, global_tick, interner);
                }
                for (dim, dp) in veh_detectors {
                    // DetectorRailBlock.entityInside: only an unpowered rail re-checks
                    let st = guard.world_for(dim).map(|w| w.get_block(dp)).unwrap_or(0);
                    if atomic_data::block_state::get_property(st, "powered") == Some("false") {
                        self.block_entity_check_locked(&mut guard, dim, dp);
                    }
                }
                self.tick_hopper_minecarts(&mut guard);
            }
            crate::vanilla::minecart::late_pushes(&mut guard);
            self.tidy_riding(&mut guard);
            timings.mob_ai_ns += t0.elapsed().as_nanos() as u64;
        }

        // 5b. Projectiles
        self.tick_projectiles(&mut guard, interner);
        self.tick_things(&mut guard, interner);
        self.tick_portals(&mut guard, interner);
        self.tick_minecarts(&mut guard, interner);
        if global_tick % 600 == 0 {
            guard.tidy_extras();
        }

        // 6. Dropped Item Entities: flowing-water current push, auto-pickup by nearby players & 5-min despawn
        if !guard.dropped_items.is_empty() {
            let t0 = Instant::now();
            let mut picked_up: Vec<(usize, i32, i32, ItemStack)> = Vec::new();
            let mut despawned: Vec<usize> = Vec::new();
            for i in 0..guard.dropped_items.len() {
                // Vanilla ItemEntity.tick physics (gravity, drag, collisions, fluid push, bubble columns).
                let cur_dim = guard.dropped_items[i].dimension;
                let it = &guard.dropped_items[i];
                if it.item.count == 0 {
                    // Another one took it in.
                    despawned.push(i);
                    continue;
                }
                let was = [it.x, it.y, it.z];
                let dry = !it.in_water && it.tick_count > 0;
                {
                    let (dropped, w) = guard.dropped_items_and_world(cur_dim);
                    crate::vanilla::entity_tick::tick_item(w, &mut dropped[i]);
                }
                let it = &guard.dropped_items[i];
                if dry && it.in_water {
                    let (at, v, id) = ([it.x, it.y, it.z], [it.vx, it.vy, it.vz], it.entity_id);
                    self.splash(&mut guard, cur_dim, at, v, id, "entity.generic.splash", 6);
                }
                let step = guard.dropped_items[i].step.take();
                let came = step.as_ref().map(|s| s.from);
                if let Some(step) = step {
                    let it = &guard.dropped_items[i];
                    let (id, at, ground) = (it.entity_id, [it.x, it.y, it.z], it.on_ground);
                    if step.fell > 0.0 {
                        let below = BlockPos::new(it.x.floor() as i32, (it.y - 0.2f32 as f64).floor() as i32, it.z.floor() as i32);
                        self.hit_the_ground(&mut guard, id, step.fell, below);
                    }
                    self.touch_blocks(&mut guard, id, cur_dim, step.from, at, (0.25, 0.25), ground);
                }
                if !self.item_suffers(&mut guard, i, came) {
                    despawned.push(i);
                    guard.dropped_items[i].item.count = 0;
                    continue;
                }
                let it = &guard.dropped_items[i];
                let moved = [it.x, it.y, it.z].iter().zip(was).any(|(a, b)| a.floor() != b.floor());
                if it.tick_count % if moved { 2 } else { 40 } == 0 {
                    self.merge_items(&mut guard, i, |k| picked_up.iter().any(|p| p.0 == k));
                    if guard.dropped_items[i].item.count == 0 {
                        despawned.push(i);
                        continue;
                    }
                }
                let (it_eid, it_dim, it_x, it_y, it_z, it_item) = {
                    let it = &mut guard.dropped_items[i];
                    if it.age_ticks != crate::vanilla::lying::FOREVER {
                        it.age_ticks = it.age_ticks.saturating_add(1);
                    }
                    if it.age_ticks >= crate::vanilla::lying::LIFETIME {
                        despawned.push(i);
                        continue;
                    }
                    if it.pickup_delay > 0 {
                        continue;
                    }
                    (it.entity_id, it.dimension, it.x, it.y, it.z, it.item)
                };
                // Player.aiStep: everything within a block sideways and half a block up and down
                let item_box = atomic_world::physics::Aabb::of_entity(it_x, it_y, it_z, 0.25, 0.25);
                let owner = guard.extra_nbt(it_eid).and_then(|n| crate::vanilla::entity_state::uuid_from(n.get("Owner")));
                for p in guard.players.values() {
                    if p.dimension != it_dim || p.vitals.is_dead || p.gamemode == 3 || owner.is_some_and(|u| u != p.uuid) {
                        continue;
                    }
                    let b = crate::vanilla::player_move::bb(p);
                    let reach = atomic_world::physics::Aabb {
                        min: [b.min[0] - 1.0, b.min[1] - 0.5, b.min[2] - 1.0],
                        max: [b.max[0] + 1.0, b.max[1] + 0.5, b.max[2] + 1.0],
                    };
                    if reach.intersects(&item_box) {
                        picked_up.push((i, it_eid, p.entity_id, it_item));
                        break;
                    }
                }
            }
            let mut rm_indices: Vec<usize> = Vec::new();
            for (idx, item_eid, player_eid, stack) in picked_up {
                let rem = guard
                    .players
                    .get_mut(&player_eid)
                    .map(|p| {
                        let r = p.inventory.add_stack(stack);
                        r
                    })
                    .unwrap_or(stack.count);
                if rem < stack.count {
                    let collected = stack.count - rem;
                    // ServerPlayer.onItemPickup
                    if let Some(by) = guard.thrower_of(item_eid).and_then(|t| guard.subject(t)) {
                        self.criterion_entity(&mut guard, player_eid, "thrown_item_picked_up_by_player", &by, &stack);
                    }
                    guard.to_watchers(item_eid, encode_take_item_entity(item_eid, player_eid, collected as i32, comp));
                    self.award_stat(&mut guard, player_eid, crate::vanilla::stats::PICKED_UP, stack.item_id as u16, collected as i32);
                    if rem == 0 {
                        rm_indices.push(idx);
                    } else {
                        guard.dropped_items[idx].item.count = rem;
                    }
                    guard.survival_dirty = true;
                }
            }
            rm_indices.extend(despawned);
            rm_indices.extend((0..guard.dropped_items.len()).filter(|i| guard.dropped_items[*i].item.count == 0));
            rm_indices.sort_unstable();
            rm_indices.dedup();
            for idx in rm_indices.into_iter().rev() {
                if idx < guard.dropped_items.len() {
                    guard.dropped_items.remove(idx);
                }
            }
            timings.items_ns += t0.elapsed().as_nanos() as u64;
        }

        // 7. Block entities, after every entity
        let t0 = Instant::now();
        for dim in guard.dimensions() {
            if guard.world_for(dim).is_some_and(|w| w.has_moving_pistons()) {
                let ev = guard.world_for_mut(dim).process_moving_pistons(global_tick, interner);
                self.broadcast_world_events_locked(&mut guard, dim, ev);
            }
        }
        self.tick_block_entities(&mut guard);
        self.tick_sculk(&mut guard);
        timings.furnaces_ns += t0.elapsed().as_nanos() as u64;
        } // end runs_normally (sections 4-6)
        self.tick_cameras(&mut guard);
        // Whatever pushed them, players are carried along once everything else has moved.
        self.carry_players(&mut guard);
        self.tick_shoulders(&mut guard);
        let tracking = profile.then(Instant::now);
        self.track_entities(&mut guard);
        timings.tracking_ns += profile_elapsed(tracking);
        // ServerPlayer.doTick: health and experience when they changed
        for p in guard.players.values_mut() {
            if p.vitals.dirty_xp {
                p.vitals.dirty_xp = false;
                let _ = p.tx.try_send(encode_set_experience(p.vitals.xp_progress, p.vitals.xp_level, p.vitals.xp_total, comp));
            }
            if p.vitals.health_changed() {
                let _ = p.tx.try_send(encode_set_health(p.vitals.health, p.vitals.food, p.vitals.saturation, comp));
            }
        }
        self.tick_advancements(&mut guard);
        self.tick_scores(&mut guard);
        self.sync_players(&mut guard);
        if server_tick % 20 == 0 || guard.players.values().any(|p| p.tab.is_none()) {
            self.sync_tab(&mut guard);
        }
        self.tick_scene(&mut guard, server_tick);
        self.sync_waypoints(&mut guard);
        self.send_acks(&mut guard);

        if let Some(done) = guard.tick_rate.sprint_after_run() {
            let _ = done;
            let pkt = encode_ticking_state(guard.tick_rate.tickrate, guard.tick_rate.frozen, comp);
            for p in guard.players.values() {
                let _ = p.tx.try_send(pkt.clone());
            }
        }
        } // end simulation runs
        let global_tick = outer_global_tick;

        // Periodic durability flush every 200 ticks (10s)
        if global_tick % 200 == 0 && guard.worlds.more.iter().any(|r| r.mutations() != r.saved) {
            guard.survival_dirty = true;
        }
        let save_snapshot = profile.then(Instant::now);
        let mut deltas_out = Vec::new();
        let mut sections_out = Vec::new();
        let mut meta_out = None;
        if global_tick.saturating_sub(guard.last_flush_tick) >= 200
            && (guard.worlds.first.is_dirty() || guard.survival_dirty)
        {
            deltas_out = guard.worlds.first.take_dirty_deltas();
            sections_out = guard.worlds.first.take_dirty_sections();
            meta_out = Some(guard.meta.clone());
            // Blocks without the ticks that belong to them would stand still.
            if guard.survival_dirty || guard.saved_running || guard.is_running() {
                self.save(&mut guard, true);
            }
            guard.last_flush_tick = global_tick;
        }
        timings.save_snapshot_ns += profile_elapsed(save_snapshot);
        // A portal can replace the player's world during this tick. Take snapshots
        // after simulation so the batch includes the latest world changes.
        let chunk_snapshot = profile.then(Instant::now);
        // Players who get the same chunk share one snapshot of it: nothing changes in between.
        let mut snaps = Vec::new();
        let mut known: FxHashMap<(Dimension, ChunkPos), usize> = FxHashMap::default();
        let chunk_jobs: Vec<_> = chunk_jobs
            .into_iter()
            .filter_map(|(eid, epoch, mut batch)| {
                let p = guard.players.get(&eid).filter(|p| p.chunk_sender.epoch == epoch)?;
                batch.retain(|c| p.loaded_chunks.contains(c));
                if batch.is_empty() {
                    return None;
                }
                let dim = p.dimension;
                let extra = crate::vanilla::block_sync::chunk_block_entities(&guard, dim, &batch, comp);
                let w = guard.world_for_mut(dim);
                let of = |c: ChunkPos| {
                    *known.entry((dim, c)).or_insert_with(|| {
                        snaps.push((w.source.clone(), c, w.snapshot(c)));
                        snaps.len() - 1
                    })
                };
                let wanted: Vec<usize> = batch.into_iter().map(of).collect();
                Some((eid, epoch, wanted, extra))
            })
            .collect();
        timings.chunk_snapshot_ns += profile_elapsed(chunk_snapshot);
        let player_breaks = std::mem::take(&mut guard.pending_player_breaks);
        let access = guard.take_access();
        drop(guard);
        for (eid, pos) in player_breaks {
            let act = PlayerActionPacket { status: 255, location: pos, face: 1, sequence: -1 };
            self.handle_dig(eid, &act, self.game_time.load(Ordering::Relaxed), interner);
        }
        // Chunk encoding happens off the tenant lock, on every tick thread that has nothing to do.
        let chunk_encode = profile.then(Instant::now);
        let encode = |(source, c, snap): &(Arc<WorldSource>, ChunkPos, ChunkSnapshot)| {
            // Which thread waits for terrain is noted for each thread.
            let _live = atomic_world::source::Live::enter();
            encode_chunk_from_snapshot(source, *c, snap, comp, interner, wire_cache)
        };
        let encoded: Vec<Bytes> = if snaps.len() > 1 {
            snaps.par_iter().with_max_len(1).map(encode).collect()
        } else {
            snaps.iter().map(encode).collect()
        };
        timings.chunk_encode_ns += profile_elapsed(chunk_encode);
        for (eid, epoch, wanted, extra) in chunk_jobs {
            let count = wanted.len() as i32;
            // Serialize enqueueing with respawn and dimension changes, which can
            // also happen from a connection task while the batch is encoding.
            let chunk_enqueue = profile.then(Instant::now);
            let mut g = self.inner.lock();
            if let Some(p) = g.players.get_mut(&eid).filter(|p| p.chunk_sender.epoch == epoch) {
                p.chunk_sender.unacked += 1;
                let _ = p.tx.try_send(encode_chunk_batch_start(comp));
                for pkt in wanted.into_iter().map(|i| encoded[i].clone()).chain(extra) {
                    let _ = p.tx.try_send(pkt);
                }
                let _ = p.tx.try_send(encode_chunk_batch_finished(count, comp));
            }
            timings.chunk_enqueue_ns += profile_elapsed(chunk_enqueue);
        }

        TenantTickResult {
            access,
            should_hibernate: false,
            dirty_deltas: deltas_out,
            dirty_sections: sections_out,
            meta_snapshot: meta_out,
            timings,
        }
    }

    pub fn estimated_ram_bytes(&self) -> usize {
        let guard = self.inner.lock();
        std::mem::size_of::<Self>()
            + guard.worlds.all().map(|w| w.estimated_ram_bytes()).sum::<usize>()
            + guard.players.len() * (std::mem::size_of::<ConnectedPlayer>() + 512)
            + guard.mobs.len() * std::mem::size_of::<WorldMob>()
            + guard.dropped_items.len() * std::mem::size_of::<DroppedItemEntity>()
            + guard.block_entities.len() * 256
            + guard.offline_players.len() * 72
    }

    pub fn summary(&self) -> TenantSummary {
        let est_ram = self.estimated_ram_bytes();
        let guard = self.inner.lock();
        TenantSummary {
            host: guard.meta.host.clone(),
            state: "hot",
            pinned_hot: self.pinned_hot.load(Ordering::Relaxed),
            seed: guard.meta.seed.to_string(),
            gamemode: guard.meta.gamemode,
            max_players: guard.meta.max_players,
            online_players: guard.players.len(),
            world_age: guard.meta.world_age,
            time_of_day: guard.meta.time_of_day,
            motd: guard.meta.motd.clone(),
            modified_chunks: guard.worlds.first.chunks.len(),
            total_mutations: guard.worlds.first.total_mutations,
            est_ram_bytes: est_ram,
        }
    }

    pub fn detail(&self) -> TenantDetail {
        let est_ram = self.estimated_ram_bytes();
        let guard = self.inner.lock();
        let players = guard
            .players
            .values()
            .map(|p| PlayerSnapshot {
                entity_id: p.entity_id,
                uuid: p.uuid.to_string(),
                username: p.username.clone(),
                x: (p.x * 100.0).round() / 100.0,
                y: (p.y * 100.0).round() / 100.0,
                z: (p.z * 100.0).round() / 100.0,
                gamemode: p.gamemode,
                held_slot: p.held_slot,
            })
            .collect();
        TenantDetail {
            summary: TenantSummary {
                host: guard.meta.host.clone(),
                state: "hot",
                pinned_hot: self.pinned_hot.load(Ordering::Relaxed),
                seed: guard.meta.seed.to_string(),
                gamemode: guard.meta.gamemode,
                max_players: guard.meta.max_players,
                online_players: guard.players.len(),
                world_age: guard.meta.world_age,
                time_of_day: guard.meta.time_of_day,
                motd: guard.meta.motd.clone(),
                modified_chunks: guard.worlds.first.chunks.len(),
                total_mutations: guard.worlds.first.total_mutations,
                est_ram_bytes: est_ram,
            },
            players,
            offline_players_count: guard.offline_players.len(),
            mobs_count: guard.mobs.len(),
            scheduled_ticks: guard.worlds.first.scheduled_tick_count(),
        }
    }

    pub fn execute_admin_command(
        &self,
        cmd_line: &str,
        current_tick: u64,
        interner: &SectionInterner,
    ) -> String {
        let trimmed = cmd_line.trim().trim_start_matches('/');
        let parts: Vec<&str> = trimmed.split_whitespace().collect();
        if parts.is_empty() {
            return "Empty command".into();
        }
        let mut guard = self.inner.lock();
        let comp = self.compression;
        guard.push_log("CMD", format!("/{trimmed}"));

        let output = match parts[0] {
            "say" if parts.len() >= 2 => {
                let msg = format!("[Server] {}", parts[1..].join(" "));
                let pkt = encode_system_chat(&msg, false, comp);
                let n = guard.players.len();
                for p in guard.players.values() {
                    let _ = p.tx.try_send(pkt.clone());
                }
                format!("Broadcast to {n} player(s): {msg}")
            }
            "seed" => format!("Seed: {}", guard.meta.seed),
            "who" | "list" => {
                let names: Vec<&str> = guard.players.values().map(|p| p.username.as_str()).collect();
                format!(
                    "{}/{} online: {}",
                    names.len(),
                    guard.meta.max_players,
                    if names.is_empty() {
                        "(none)".into()
                    } else {
                        names.join(", ")
                    }
                )
            }
            "time" if parts.len() >= 2 => {
                let new_t = match parts[1] {
                    "day" => Some(1000i64),
                    "noon" => Some(6000),
                    "sunset" => Some(12000),
                    "night" => Some(13000),
                    "midnight" => Some(18000),
                    "set" if parts.len() >= 3 => parts[2].parse::<i64>().ok(),
                    _ => parts[1].parse::<i64>().ok(),
                };
                if let Some(t) = new_t {
                    guard.meta.time_of_day = t;
                    guard.state.time_chosen = !guard.features().time_cycle;
                    let pkt = encode_update_time(guard.meta.world_age, t, true, comp);
                    for p in guard.players.values() {
                        let _ = p.tx.try_send(pkt.clone());
                    }
                    format!("Time set to {t}")
                } else {
                    "Usage: time <day|noon|night|midnight|ticks>".into()
                }
            }
            "getblock" if parts.len() >= 4 => {
                if let (Ok(x), Ok(y), Ok(z)) = (
                    parts[1].parse::<i32>(),
                    parts[2].parse::<i32>(),
                    parts[3].parse::<i32>(),
                ) {
                    let st = guard.worlds.first.get_block(BlockPos::new(x, y, z));
                    format!("({x}, {y}, {z}) = state_id {st}")
                } else {
                    "Usage: getblock <x> <y> <z>".into()
                }
            }
            "setblock" if parts.len() >= 5 => {
                if let (Ok(x), Ok(y), Ok(z)) = (
                    parts[1].parse::<i32>(),
                    parts[2].parse::<i32>(),
                    parts[3].parse::<i32>(),
                ) {
                    let st = parts[4]
                        .parse::<u16>()
                        .ok()
                        .or_else(|| blocks::block_from_name(parts[4]));
                    if let Some(block_id) = st {
                        let pos = BlockPos::new(x, y, z);
                        if let Some((_, ev)) =
                            guard
                                .worlds
                                .first
                                .set_block_with_events(pos, block_id, current_tick, interner)
                        {
                            self.broadcast_world_events_locked(&mut guard, Dimension::OVERWORLD, ev);
                        }
                        format!("Set ({x}, {y}, {z}) = {} (state {block_id})", parts[4])
                    } else {
                        format!("Unknown block: {}", parts[4])
                    }
                } else {
                    "Usage: setblock <x> <y> <z> <block>".into()
                }
            }
            "give" if parts.len() >= 2 => {
                // Support BOTH vanilla `/give @s <item> [count]` and shorthand `/give <item> [count]`
                let (item_arg, count_arg) = if parts[1].starts_with('@') || parts.len() >= 3 && items::item_from_name(parts[1]).is_none() && parts[1].parse::<i32>().is_err() {
                    (parts.get(2).copied().unwrap_or(""), parts.get(3).copied())
                } else {
                    (parts[1], parts.get(2).copied())
                };
                let item_id = item_arg
                    .parse::<i32>()
                    .ok()
                    .or_else(|| items::item_from_name(item_arg));
                let count = count_arg
                    .and_then(|s| s.parse::<u8>().ok())
                    .unwrap_or(1)
                    .clamp(1, 64);
                if let Some(id) = item_id {
                    let n = guard.players.len();
                    for p in guard.players.values_mut() {
                        p.inventory.add_item(id, count);
                    }
                    guard.survival_dirty = true;
                    format!("Gave {} x{count} to {n} player(s)", items::item_name(id))
                } else {
                    format!("Unknown item: {}", parts[1])
                }
            }
            "gamemode" if parts.len() >= 2 => {
                let gm: Option<u8> = match parts[1] {
                    "0" | "survival" => Some(0),
                    "1" | "creative" => Some(1),
                    "2" | "adventure" => Some(2),
                    "3" | "spectator" => Some(3),
                    _ => None,
                };
                if let Some(g) = gm {
                    guard.meta.gamemode = g;
                    let ids: Vec<i32> = guard.players.keys().copied().collect();
                    for eid in ids {
                        self.set_gamemode(&mut guard, eid, g);
                    }
                    format!("Default gamemode set to {g}")
                } else {
                    "Usage: gamemode <survival|creative|adventure|spectator>".into()
                }
            }
            "kick" if parts.len() >= 2 => {
                let target = parts[1];
                let reason = if parts.len() > 2 {
                    parts[2..].join(" ")
                } else {
                    "Kicked by administrator".into()
                };
                let found_id = guard
                    .players
                    .values()
                    .find(|p| p.username.eq_ignore_ascii_case(target))
                    .map(|p| p.entity_id);
                if let Some(eid) = found_id {
                    if let Some(p) = guard.players.remove(&eid) {
                        let disc = encode_play_disconnect(&reason, comp);
                        let _ = p.tx.try_send(disc);
                        self.online_count
                            .store(guard.players.len() as u32, Ordering::Relaxed);
                        format!("Kicked {} ({reason})", p.username)
                    } else {
                        format!("Player {target} not found")
                    }
                } else {
                    format!("Player {target} not online")
                }
            }
            "kickall" => {
                let disc = encode_play_disconnect("Server hibernating", comp);
                let n = guard.players.len();
                for p in guard.players.values() {
                    let _ = p.tx.try_send(disc.clone());
                }
                guard.players.clear();
                self.online_count.store(0, Ordering::Relaxed);
                format!("Disconnected {n} player(s)")
            }
            "stats" => {
                format!(
                    "Active mobs={}, dropped_items={}, block_entities={}, scheduled_ticks={}, nether_loaded={}, end_loaded={}",
                    guard.mobs.len(),
                    guard.dropped_items.len(),
                    guard.block_entities.len(),
                    guard.worlds.first.scheduled_tick_count(),
                    guard.worlds.nether.is_some(),
                    guard.worlds.end.is_some()
                )
            }
            _ => {
                "Commands: say, list, seed, time, getblock, setblock, give, gamemode, kick, kickall, stats"
                    .into()
            }
        };
        guard.push_log("INFO", output.clone());
        output
    }

    pub fn console_logs_snapshot(&self) -> Vec<ConsoleLine> {
        self.inner.lock().console_logs.iter().cloned().collect()
    }
}

/// `SoundSource` ordinals.
pub(crate) const SOUND_BLOCKS: i32 = 4;

/// `Projectile.shootFromRotation(shooter, xRot, yRot, 0, velocity, inaccuracy)` motion (without
/// the shooter's known movement), with the vanilla triangular spread.
pub(crate) fn shoot_from_rotation(yaw: f32, pitch: f32, velocity: f32, inaccuracy: f32, seed: u64) -> [f64; 3] {
    let r = std::f32::consts::PI / 180.0;
    let x = (-(yaw * r).sin() * (pitch * r).cos()) as f64;
    let y = (-(pitch * r).sin()) as f64;
    let z = ((yaw * r).cos() * (pitch * r).cos()) as f64;
    let len = (x * x + y * y + z * z).sqrt();
    let spread = 0.0172275 * inaccuracy as f64;
    let tri = |k: u64| spread * (rnd_unit(seed ^ k) - rnd_unit(seed ^ (k << 8)));
    let v = velocity as f64;
    [(x / len + tri(1)) * v, (y / len + tri(2)) * v, (z / len + tri(3)) * v]
}

/// Deterministic uniform [0, 1) from a seed (splitmix64).
pub(crate) fn rnd_unit(seed: u64) -> f64 {
    let mut z = seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^= z >> 31;
    (z >> 11) as f64 / (1u64 << 53) as f64
}

/// `BlockState.getDestroyProgress(player)`: `Player.getDestroySpeed / hardness / (30 | 100)`.
pub(crate) fn player_destroy_progress(g: &TenantInner, p: &ConnectedPlayer, state: u16) -> f32 {
    let hardness = atomic_data::block_def_for_state(state).hardness;
    if hardness < 0.0 {
        return 0.0;
    }
    if hardness == 0.0 {
        return 1.0;
    }
    let held = p.inventory.hotbar_slot(p.held_slot);
    let tool = crate::vanilla::traits::tool(&held);
    let harvest = crate::vanilla::drops::correct_tool(state, held);
    let mut f = tool.map_or(1.0, |t| t.speed(state));
    let own = crate::vanilla::living::player_attributes(p);
    let attribute = |n: &str| {
        use crate::vanilla::attributes as at;
        at::attr_id(n).map_or(1.0, |i| at::compute_value(at::AttrHolder::Player, i, at::get(&own, i)) as f32)
    };
    if f > 1.0 {
        f += attribute("mining_efficiency");
    }
    let haste = p.vitals.haste_level();
    if haste > 0 {
        f *= 1.0 + haste as f32 * 0.2;
    }
    let fatigue = p.vitals.effects.level(crate::combat::effect_id::MINING_FATIGUE);
    if fatigue > 0 {
        f *= match fatigue - 1 {
            0 => 0.3,
            1 => 0.09,
            2 => 0.0027,
            _ => 8.1e-4,
        };
    }
    f *= attribute("block_break_speed");
    let eye = BlockPos::new(p.x.floor() as i32, (p.y + 1.62).floor() as i32, p.z.floor() as i32);
    if g.world_for(p.dimension).is_some_and(|w| blocks::is_water_or_waterlogged(w.get_block(eye))) {
        f *= attribute("submerged_mining_speed");
    }
    if !p.on_ground {
        f *= 0.2;
    }
    f / hardness / if harvest { 30.0 } else { 100.0 }
}

/// What a player typed, for the log. Nobody can start a line of their own there or color the terminal, and what is
/// very long is cut off.
fn one_line(text: &str) -> String {
    const MOST: usize = 1000;
    let mut line = String::with_capacity(text.len().min(MOST));
    for (i, c) in text.chars().enumerate() {
        if i == MOST {
            line.push('…');
            break;
        }
        // The last two break lines, too, but are no control characters.
        if c.is_control() || matches!(c, '\u{2028}' | '\u{2029}') {
            line.extend(c.escape_default());
        } else {
            line.push(c);
        }
    }
    line
}

/// `Level.updateSkyBrightness` skyDarken and `getTimeOfDay(1.0)` (celestial angle, 0..1).
pub(crate) fn sky_darken_and_angle(g: &TenantInner, dim: Dimension) -> (i32, f64) {
    let day = g.day_time(dim).rem_euclid(24_000) as f64;
    let d = (day / 24000.0 - 0.25).rem_euclid(1.0);
    let celestial = (d * 2.0 + (0.5 - (d * std::f64::consts::PI).cos() / 2.0)) / 3.0;
    let weather = g.weather(dim);
    let rain = weather.rain_level as f64;
    let thunder = weather.thunder_level as f64 * rain;
    let d2 = 0.5 + 2.0 * ((celestial * std::f64::consts::TAU).cos()).clamp(-0.25, 0.25);
    let sky_darken = ((1.0 - d2 * (1.0 - rain * 5.0 / 16.0) * (1.0 - thunder * 5.0 / 16.0)) * 11.0) as i32;
    (sky_darken, celestial)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_players_type_stays_on_one_line_of_the_log() {
        assert_eq!(one_line("tell Notch Grüße \u{a7}a!"), "tell Notch Grüße \u{a7}a!");
        assert_eq!(one_line("say hi\n\u{1b}[31mfake\u{2028}"), "say hi\\n\\u{1b}[31mfake\\u{2028}");
        assert_eq!(one_line(&"ä".repeat(1000)), "ä".repeat(1000));
        assert_eq!(one_line(&"ä".repeat(1001)), "ä".repeat(1000) + "…");
    }

    #[test]
    fn spawn_protection_is_a_square_of_any_height() {
        let mid = BlockPos::new(-5, 64, 20);
        let safe = |x: i32, y: i32, z: i32| in_square(mid, BlockPos::new(x, y, z), 16);
        assert!(safe(-5, 64, 20) && safe(11, -64, 36) && safe(-21, 319, 4));
        assert!(!safe(12, 64, 20) && !safe(-22, 64, 20) && !safe(-5, 64, 37) && !safe(-5, 64, 3));
    }
}

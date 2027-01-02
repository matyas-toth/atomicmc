//! Where the game asks plugins, and tells them. Each function is cheap when nobody listens, and builds the event only
//! when somebody does.

use super::values;
use crate::tenant::{TenantInner, TenantRuntime};
use crate::vanilla::damage_data::{tag, DAMAGE_SEMANTICS};
use crate::vanilla::living::damage_tags;
use crate::worlds::config::Spot;
use atomic_plugin_api::*;
use atomic_protocol::items::ItemStack;
use atomic_protocol::types::BlockPos;
use atomic_world::asks::{self, Ask};
use atomic_world::Dimension;

/// Whether any plugin wants to hear of something.
pub fn listens(g: &TenantInner, kind: EventKind, phase: Phase) -> bool {
    g.plugins.as_ref().is_some_and(|c| c.hears(kind, phase))
}

fn hand(hand: u8) -> Hand {
    if hand == 0 { Hand::Main } else { Hand::Off }
}

impl TenantRuntime {
    fn asker(&self, g: &TenantInner, kind: EventKind, eid: i32) -> Option<Player> {
        listens(g, kind, Phase::Before).then(|| Self::plugin_player(g, eid)).flatten()
    }

    fn teller(&self, g: &TenantInner, kind: EventKind, eid: i32) -> Option<Player> {
        listens(g, kind, Phase::After).then(|| Self::plugin_player(g, eid)).flatten()
    }

    /// The attack button: on a block, or at nothing.
    pub(crate) fn may_click(&self, g: &mut TenantInner, eid: i32, pos: Option<BlockPos>) -> bool {
        let Some(player) = self.asker(g, EventKind::LeftClick, eid) else { return true };
        let dim = g.players[&eid].dimension;
        let block = pos.map(|pos| (values::api_pos(pos), values::block(g.world_for_mut(dim).get_block(pos))));
        let (pos, block) = block.unzip();
        let (world, dimension) = (values::api_world(dim), values::api_dimension(dim));
        let item = values::item(&self.hand_item(g, eid, 0));
        self.may_happen(g, LeftClick { player, world, dimension, pos, block, item }.into()).is_some()
    }

    pub(crate) fn may_break(&self, g: &mut TenantInner, eid: i32, pos: BlockPos, state: u16) -> bool {
        let Some(player) = self.asker(g, EventKind::BlockBreak, eid) else { return true };
        let (world, dimension) = (values::api_world(g.players[&eid].dimension), values::api_dimension(g.players[&eid].dimension));
        self.may_happen(g, BlockBreak { player, world, dimension, pos: values::api_pos(pos), block: values::block(state) }.into()).is_some()
    }

    pub(crate) fn broke(&self, g: &mut TenantInner, eid: i32, pos: BlockPos, state: u16) {
        let Some(player) = self.teller(g, EventKind::BlockBreak, eid) else { return };
        let (world, dimension) = (values::api_world(g.players[&eid].dimension), values::api_dimension(g.players[&eid].dimension));
        self.happened(g, BlockBreak { player, world, dimension, pos: values::api_pos(pos), block: values::block(state) }.into());
    }

    pub(crate) fn may_place(&self, g: &mut TenantInner, eid: i32, pos: BlockPos, state: u16, by: u8) -> bool {
        let Some(player) = self.asker(g, EventKind::BlockPlace, eid) else { return true };
        let (world, dimension) = (values::api_world(g.players[&eid].dimension), values::api_dimension(g.players[&eid].dimension));
        let event = BlockPlace { player, world, dimension, pos: values::api_pos(pos), block: values::block(state), hand: hand(by) };
        self.may_happen(g, event.into()).is_some()
    }

    pub(crate) fn placed(&self, g: &mut TenantInner, eid: i32, pos: BlockPos, by: u8) {
        let Some(player) = self.teller(g, EventKind::BlockPlace, eid) else { return };
        let dim = g.players[&eid].dimension;
        let block = values::block(g.world_for_mut(dim).get_block(pos));
        let (world, dimension) = (values::api_world(dim), values::api_dimension(dim));
        self.happened(g, BlockPlace { player, world, dimension, pos: values::api_pos(pos), block, hand: hand(by) }.into());
    }

    fn block_use(&self, g: &mut TenantInner, player: Player, eid: i32, pos: BlockPos, by: u8, item: &ItemStack) -> Event {
        let dim = g.players[&eid].dimension;
        let block = values::block(g.world_for_mut(dim).get_block(pos));
        let (world, dimension) = (values::api_world(dim), values::api_dimension(dim));
        BlockUse { player, world, dimension, pos: values::api_pos(pos), block, hand: hand(by), item: values::item(item) }.into()
    }

    pub(crate) fn may_use_block(&self, g: &mut TenantInner, eid: i32, pos: BlockPos, by: u8) -> bool {
        let Some(player) = self.asker(g, EventKind::BlockUse, eid) else { return true };
        let item = self.hand_item(g, eid, by);
        let event = self.block_use(g, player, eid, pos, by, &item);
        self.may_happen(g, event).is_some()
    }

    pub(crate) fn used_a_block(&self, g: &mut TenantInner, eid: i32, pos: BlockPos, by: u8, item: &ItemStack) {
        let Some(player) = self.teller(g, EventKind::BlockUse, eid) else { return };
        let event = self.block_use(g, player, eid, pos, by, item);
        self.happened(g, event);
    }

    pub(crate) fn may_use_item(&self, g: &mut TenantInner, eid: i32, by: u8) -> bool {
        let Some(player) = self.asker(g, EventKind::ItemUse, eid) else { return true };
        let Some(item) = values::item(&self.hand_item(g, eid, by)) else { return true };
        self.may_happen(g, ItemUse { player, hand: hand(by), item }.into()).is_some()
    }

    pub(crate) fn used_an_item(&self, g: &mut TenantInner, eid: i32, by: u8, item: &ItemStack) {
        let Some(player) = self.teller(g, EventKind::ItemUse, eid) else { return };
        let Some(item) = values::item(item) else { return };
        self.happened(g, ItemUse { player, hand: hand(by), item }.into());
    }

    pub(crate) fn may_swap(&self, g: &mut TenantInner, eid: i32) -> bool {
        let Some(player) = self.asker(g, EventKind::HandSwap, eid) else { return true };
        self.may_happen(g, HandSwap { player }.into()).is_some()
    }

    /// The keys that move a player are others than before.
    pub(crate) fn pressed(&self, g: &mut TenantInner, eid: i32, keys: u8) {
        let Some(player) = self.teller(g, EventKind::PlayerInput, eid) else { return };
        let [forward, back, left, right, jump, sneak, sprint] = [0, 1, 2, 3, 4, 5, 6].map(|i| keys & 1 << i != 0);
        self.happened(g, PlayerInput { player, forward, back, left, right, jump, sneak, sprint }.into());
    }

    pub(crate) fn may_drop(&self, g: &mut TenantInner, eid: i32, item: &ItemStack) -> bool {
        let Some(player) = self.asker(g, EventKind::ItemDrop, eid) else { return true };
        let Some(item) = values::item(item) else { return true };
        self.may_happen(g, ItemDrop { player, item }.into()).is_some()
    }

    pub(crate) fn dropped(&self, g: &mut TenantInner, eid: i32, item: &ItemStack) {
        let Some(player) = self.teller(g, EventKind::ItemDrop, eid) else { return };
        let Some(item) = values::item(item) else { return };
        self.happened(g, ItemDrop { player, item }.into());
    }

    /// Also no if a plugin has put something else into the hand meanwhile.
    pub(crate) fn may_consume(&self, g: &mut TenantInner, eid: i32, by: u8, stack: &ItemStack) -> bool {
        let Some(player) = self.asker(g, EventKind::ItemConsume, eid) else { return true };
        let Some(item) = values::item(stack) else { return true };
        self.may_happen(g, ItemConsume { player, hand: hand(by), item }.into()).is_some() && self.hand_item(g, eid, by) == *stack
    }

    pub(crate) fn has_consumed(&self, g: &mut TenantInner, eid: i32, by: u8, item: &ItemStack) {
        let Some(player) = self.teller(g, EventKind::ItemConsume, eid) else { return };
        let Some(item) = values::item(item) else { return };
        self.happened(g, ItemConsume { player, hand: hand(by), item }.into());
    }

    /// Also no if a plugin has put something else into the hand meanwhile.
    pub(crate) fn may_shoot(&self, g: &mut TenantInner, eid: i32, by: u8, stack: &ItemStack, power: f32) -> bool {
        let Some(player) = self.asker(g, EventKind::ItemShoot, eid) else { return true };
        let Some(item) = values::item(stack) else { return true };
        self.may_happen(g, ItemShoot { player, hand: hand(by), item, power }.into()).is_some() && self.hand_item(g, eid, by) == *stack
    }

    pub(crate) fn has_shot(&self, g: &mut TenantInner, eid: i32, by: u8, item: &ItemStack, power: f32) {
        let Some(player) = self.teller(g, EventKind::ItemShoot, eid) else { return };
        let Some(item) = values::item(item) else { return };
        self.happened(g, ItemShoot { player, hand: hand(by), item, power }.into());
    }

    pub(crate) fn may_use_entity(&self, g: &mut TenantInner, eid: i32, target: i32, by: u8) -> bool {
        let Some(player) = self.asker(g, EventKind::EntityUse, eid) else { return true };
        let Some(entity) = values::entity(g, target) else { return true };
        let item = values::item(&self.hand_item(g, eid, by));
        self.may_happen(g, EntityUse { player, entity, hand: hand(by), item }.into()).is_some()
    }

    pub(crate) fn may_attack(&self, g: &mut TenantInner, eid: i32, target: i32) -> bool {
        let Some(player) = self.asker(g, EventKind::EntityAttack, eid) else { return true };
        let Some(entity) = values::entity(g, target) else { return true };
        let item = values::item(&self.hand_item(g, eid, 0));
        self.may_happen(g, EntityAttack { player, entity, item }.into()).is_some()
    }

    pub(crate) fn entity_died(&self, g: &mut TenantInner, eid: i32, killer: Option<i32>) {
        if !listens(g, EventKind::EntityDeath, Phase::After) {
            return;
        }
        let Some(entity) = values::entity(g, eid) else { return };
        let killer = killer.and_then(|k| Self::plugin_player(g, k));
        self.happened(g, EntityDeath { entity, killer }.into());
    }

    /// The damage plugins leave of it, or `None` when it must not happen.
    pub(crate) fn may_hurt(&self, g: &mut TenantInner, eid: i32, amount: f32, cause: &str, by: Option<i32>) -> Option<f32> {
        let Some(player) = self.asker(g, EventKind::PlayerDamage, eid) else { return Some(amount) };
        let attacker = by.and_then(|a| values::entity(g, a));
        let event = PlayerDamage { player, amount, cause: format!("minecraft:{cause}"), attacker };
        match self.may_happen(g, event.into())? {
            Event::PlayerDamage(e) if e.amount.is_finite() => Some(e.amount.max(0.0)),
            _ => Some(amount),
        }
    }

    pub(crate) fn hurt(&self, g: &mut TenantInner, eid: i32, amount: f32, cause: &str, by: Option<i32>) {
        let Some(player) = self.teller(g, EventKind::PlayerDamage, eid) else { return };
        let attacker = by.and_then(|a| values::entity(g, a));
        self.happened(g, PlayerDamage { player, amount, cause: format!("minecraft:{cause}"), attacker }.into());
    }

    /// Whether somebody whose health is gone dies of it. If a plugin says no, they have half a heart again.
    pub(crate) fn may_die(&self, g: &mut TenantInner, eid: i32, cause: &str, by: Option<i32>) -> bool {
        let Some(player) = self.asker(g, EventKind::PlayerDeath, eid) else { return true };
        let attacker = by.and_then(|a| values::entity(g, a));
        let dies = self.may_happen(g, PlayerDeath { player, cause: format!("minecraft:{cause}"), attacker }.into()).is_some();
        if let Some(p) = g.players.get_mut(&eid).filter(|_| !dies) {
            (p.vitals.is_dead, p.vitals.health) = (false, 1.0);
        }
        dies
    }

    pub(crate) fn player_died(&self, g: &mut TenantInner, eid: i32, cause: &str, by: Option<i32>) {
        let Some(player) = self.teller(g, EventKind::PlayerDeath, eid) else { return };
        let attacker = by.and_then(|a| values::entity(g, a));
        self.happened(g, PlayerDeath { player, cause: format!("minecraft:{cause}"), attacker }.into());
    }

    pub(crate) fn respawned(&self, g: &mut TenantInner, eid: i32) {
        let Some(player) = self.teller(g, EventKind::PlayerRespawn, eid) else { return };
        self.happened(g, PlayerRespawn { player }.into());
    }

    pub(crate) fn player_joined(&self, g: &mut TenantInner, eid: i32, first_time: bool, from: Option<String>) {
        let Some(player) = self.teller(g, EventKind::PlayerJoin, eid) else { return };
        self.happened(g, PlayerJoin { player, first_time, from }.into());
    }

    pub(crate) fn player_left(&self, g: &mut TenantInner, player: Player, to: Option<String>) {
        self.figures_forget(g, player.id.0);
        if listens(g, EventKind::PlayerLeave, Phase::After) {
            self.happened(g, PlayerLeave { player, to }.into());
        }
    }

    /// What is said in the end, if anything, and whether a plugin shows it itself.
    pub(crate) fn may_chat(&self, g: &mut TenantInner, eid: i32, message: &str) -> Option<(String, bool)> {
        let Some(player) = self.asker(g, EventKind::Chat, eid) else { return Some((message.into(), false)) };
        match self.may_happen(g, Chat { player, message: message.into(), hidden: false }.into())? {
            Event::Chat(e) => Some((e.message.chars().filter(|c| *c >= ' ' && *c != '\u{7f}').take(256).collect(), e.hidden)),
            _ => None,
        }
    }

    pub(crate) fn chatted(&self, g: &mut TenantInner, eid: i32, message: &str, hidden: bool) {
        let Some(player) = self.teller(g, EventKind::Chat, eid) else { return };
        self.happened(g, Chat { player, message: message.into(), hidden }.into());
    }

    pub(crate) fn may_command(&self, g: &mut TenantInner, eid: i32, line: &str) -> bool {
        let Some(player) = self.asker(g, EventKind::PlayerCommand, eid) else { return true };
        let secret = g.plugins.as_ref().and_then(|c| crate::commands::typed::secret(&c.commands, line));
        self.may_happen(g, PlayerCommand { player, line: secret.unwrap_or_else(|| line.into()) }.into()).is_some()
    }

    /// Take out of an explosion what plugins want to keep.
    pub(crate) fn may_blow_up(
        &self, g: &mut TenantInner, dim: Dimension, at: [f64; 3], blocks: Vec<BlockPos>, source: Option<i32>,
    ) -> Vec<BlockPos> {
        if blocks.is_empty() || !listens(g, EventKind::Explosion, Phase::Before) {
            return blocks;
        }
        let source = source.and_then(|s| values::entity(g, s));
        let all = blocks.iter().map(|p| values::api_pos(*p)).collect();
        let event = Explosion { world: values::api_world(dim), dimension: values::api_dimension(dim), x: at[0], y: at[1], z: at[2], blocks: all, source };
        match self.may_happen(g, event.into()) {
            Some(Event::Explosion(e)) => {
                let keep: rustc_hash::FxHashSet<(i32, i32, i32)> = e.blocks.iter().map(|p| (p.x, p.y, p.z)).collect();
                blocks.into_iter().filter(|p| keep.contains(&(p.x, p.y, p.z))).collect()
            }
            _ => Vec::new(),
        }
    }

    /// Whether a player may get from one block into another. It may be somewhere else, or gone, when a plugin was asked.
    pub(crate) fn may_move(&self, g: &mut TenantInner, eid: i32, from: BlockPos, to: BlockPos) -> bool {
        if from == to {
            return true;
        }
        let Some(player) = self.asker(g, EventKind::PlayerMove, eid) else { return true };
        let event = Self::player_move(g, player, eid, from, to);
        self.may_happen(g, event).is_some()
    }

    pub(crate) fn player_moved(&self, g: &mut TenantInner, eid: i32, from: BlockPos, to: BlockPos) {
        if from == to {
            return;
        }
        let Some(player) = self.teller(g, EventKind::PlayerMove, eid) else { return };
        let event = Self::player_move(g, player, eid, from, to);
        self.happened(g, event);
    }

    fn player_move(g: &TenantInner, player: Player, eid: i32, from: BlockPos, to: BlockPos) -> Event {
        let dim = g.players[&eid].dimension;
        let (world, dimension) = (values::api_world(dim), values::api_dimension(dim));
        PlayerMove { player, world, dimension, from: values::api_pos(from), to: values::api_pos(to) }.into()
    }

    /// Whether somebody may be teleported within this Instance. Those who listen for it afterwards hear of it in the next
    /// tick, so whoever asks has to do it if this says yes.
    pub(crate) fn may_teleport(&self, g: &mut TenantInner, eid: i32, dim: Dimension, to: Spot, cause: TeleportCause) -> bool {
        let [before, after] = [Phase::Before, Phase::After].map(|phase| listens(g, EventKind::PlayerTeleport, phase));
        if !before && !after {
            return true;
        }
        let Some(from) = g.players.get(&eid).map(values::position) else { return true };
        let Some(player) = Self::plugin_player(g, eid) else { return true };
        let event = PlayerTeleport { player, from, to: values::api_position(dim, to), cause };
        if before && self.may_happen(g, event.clone().into()).is_none() {
            return false;
        }
        if after {
            self.happened(g, event.into());
        }
        true
    }

    /// Whether fire may appear in the air at `pos`.
    pub(crate) fn may_light(&self, g: &mut TenantInner, dim: Dimension, pos: BlockPos, cause: FireCause, by: Option<i32>) -> bool {
        if !listens(g, EventKind::BlockFire, Phase::Before) {
            return true;
        }
        let player = by.and_then(|e| Self::plugin_player(g, e));
        self.may_have_fire(g, dim, pos, false, cause, None, player)
    }

    #[allow(clippy::too_many_arguments)]
    fn may_have_fire(
        &self, g: &mut TenantInner, dim: Dimension, pos: BlockPos, burns: bool, cause: FireCause, from: Option<BlockPos>, player: Option<Player>,
    ) -> bool {
        let block = values::block(g.world_for_mut(dim).get_block(pos));
        let (world, dimension) = (values::api_world(dim), values::api_dimension(dim));
        let event = BlockFire { world, dimension, pos: values::api_pos(pos), block, burns, cause, from: from.map(values::api_pos), player };
        self.may_happen(g, event.into()).is_some()
    }

    fn may_change(&self, g: &mut TenantInner, dim: Dimension, ask: &Ask) -> bool {
        let (world, dimension) = (values::api_world(dim), values::api_dimension(dim));
        match *ask {
            Ask::Piston { pos, id, param, .. } => {
                let now = g.meta.world_age.max(0) as u64;
                let Some(plan) = asks::plan(g.world_for_mut(dim), pos, id, param, now, &self.interner) else { return true };
                let (blocks, to) = plan.moves.iter().map(|m| (values::api_pos(m.0), values::api_pos(m.1))).unzip();
                let breaks = plan.breaks.into_iter().map(values::api_pos).collect();
                let block = values::block(plan.state);
                self.may_happen(g, PistonMove { world, dimension, pos: values::api_pos(pos), block, extends: plan.extends, blocks, to, breaks }.into()).is_some()
            }
            Ask::Flow { from, to, old, liquid, .. } => {
                let (block, liquid) = (values::block(old), values::block(liquid.legacy_block()));
                self.may_happen(g, LiquidFlow { world, dimension, from: values::api_pos(from), to: values::api_pos(to), block, liquid }.into()).is_some()
            }
            Ask::Ignite { from, pos, lava, .. } => {
                let cause = if lava { FireCause::Lava } else { FireCause::Fire };
                self.may_have_fire(g, dim, pos, false, cause, Some(from), None)
            }
            Ask::Burn { from, pos, .. } => self.may_have_fire(g, dim, pos, true, FireCause::Fire, Some(from), None),
        }
    }

    /// Ask plugins about changes of the world, and make those that may happen. Pistons they set off have their turn in
    /// the same tick, as they do when nobody listens.
    pub(crate) fn answer_asks(&self, g: &mut TenantInner, dim: Dimension, asks: Vec<Ask>) {
        let now = g.meta.world_age.max(0) as u64;
        let same_tick = asks.iter().any(|a| !matches!(a, Ask::Ignite { lava: true, .. }));
        let mut asks = std::collections::VecDeque::from(asks);
        let mut left = 65_536;
        while left > 0 {
            left -= 1;
            let mut ev = match asks.pop_front() {
                Some(ask) => {
                    if !ask.stands(g.world_for_mut(dim)) || !self.may_change(g, dim, &ask) || !ask.stands(g.world_for_mut(dim)) {
                        continue;
                    }
                    asks::apply(g.world_for_mut(dim), ask, now, &self.interner)
                }
                None if same_tick => asks::rest(g.world_for_mut(dim), now, &self.interner),
                None => return,
            };
            let more = std::mem::take(&mut ev.asks);
            let done = asks.is_empty() && more.is_empty();
            asks.extend(more);
            self.broadcast_world_events_locked(g, dim, ev);
            if done && !atomic_world::vredstone::has_block_events(g.world_for_mut(dim)) {
                return;
            }
        }
    }

    /// Whether somebody may make a movement that players cannot.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn may_defy(
        &self, g: &mut TenantInner, eid: i32, vehicle: Option<i32>, from: [f64; 3], to: [f64; 3], what: Impossible, beyond: f64, total: f64,
    ) -> bool {
        let Some(player) = self.asker(g, EventKind::ImpossibleMove, eid) else { return true };
        let at = values::position(&g.players[&eid]);
        let [from, to] = [from, to].map(|[x, y, z]| Position { x, y, z, ..at });
        let vehicle = vehicle.and_then(|v| values::entity(g, v));
        self.may_happen(g, ImpossibleMove { player, vehicle, from, to, what, beyond, total }.into()).is_some()
    }

    /// Whether a mob may appear that nobody made.
    pub(crate) fn may_spawn(&self, g: &mut TenantInner, kind: &str, dim: Dimension, at: [f64; 3], cause: SpawnCause) -> bool {
        if !listens(g, EventKind::MobSpawn, Phase::Before) {
            return true;
        }
        let position = values::api_position(dim, Spot::of(at, (0.0, 0.0)));
        self.may_happen(g, MobSpawn { kind: format!("minecraft:{kind}"), position, cause }.into()).is_some()
    }

    /// Whether something other than a player may be hurt.
    pub(crate) fn may_harm(&self, g: &mut TenantInner, eid: i32, amount: f32, dtype: i32, by: Option<i32>) -> bool {
        if !listens(g, EventKind::EntityDamage, Phase::Before) || damage_tags(dtype) & tag::BYPASSES_INVULNERABILITY != 0 {
            return true;
        }
        let Some(entity) = values::entity(g, eid) else { return true };
        let attacker = by.and_then(|a| values::entity(g, a));
        let cause = format!("minecraft:{}", DAMAGE_SEMANTICS.get(dtype as usize).map_or("generic", |d| d.0));
        self.may_happen(g, EntityDamage { entity, amount, cause, attacker }.into()).is_some()
    }

    /// Whether an entity may change a block in a way of its own.
    pub(crate) fn may_alter(&self, g: &mut TenantInner, eid: i32, dim: Dimension, pos: BlockPos) -> bool {
        if !listens(g, EventKind::EntityChangeBlock, Phase::Before) {
            return true;
        }
        let entity = values::entity(g, eid);
        let block = values::block(g.world_for_mut(dim).get_block(pos));
        let (world, dimension) = (values::api_world(dim), values::api_dimension(dim));
        self.may_happen(g, EntityChangeBlock { entity, world, dimension, pos: values::api_pos(pos), block }.into()).is_some()
    }
}

//! What happens in an Instance.

use crate::{Block, BlockPos, Click, Dimension, Entity, Hand, Item, Player, PlayerId, Position, Text, World};
use serde::{Deserialize, Serialize};

/// When a handler hears of an event.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    /// It has not happened yet. The handler may deny it, and change it where the event says so.
    Before,
    /// It happened.
    After,
}

/// What a plugin makes of an event. Only a `before` handler has a say.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default)]
pub struct EventReply {
    /// It must not happen. No later handler is asked.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub deny: bool,
    /// Shown to the player above the hotbar when it is denied.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<Text>,
    /// The event with the changes the plugin made to it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub event: Option<Event>,
}

/// Where fire comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum FireCause {
    /// Other fire: it spreads, or burns a block.
    Fire,
    Lava,
    Lightning,
    Explosion,
    /// A small fireball, as of a blaze or a dispenser.
    Fireball,
    /// A dispenser with flint and steel.
    Dispenser,
    /// A player with flint and steel or a fire charge.
    Player,
}

/// Why a mob comes into the world.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum SpawnCause {
    /// By itself: in the dark, on a meadow, or as a phantom, a cat, a patrol, a siege or a wandering trader.
    Natural,
    /// An animal that is there when land is seen for the first time.
    Terrain,
    /// A mob spawner or trial spawner.
    Spawner,
}

/// Why somebody is teleported.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum TeleportCause {
    EnderPearl,
    /// Chorus fruit, or whatever else has its effect.
    ChorusFruit,
    NetherPortal,
    EndPortal,
    EndGateway,
    /// `/tp`, `/spreadplayers`, `/world tp` and others, whoever runs them.
    Command,
    /// A plugin, with `teleport` or `teleport_to`.
    Plugin,
    /// An action of an NPC or a hologram.
    Action,
    /// A spectator goes to somebody, or looks through their eyes.
    Spectate,
}

/// What about a movement is not possible.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum Impossible {
    /// Faster than it can run
    RunsTooFast,
    /// Faster through the air than its jump or fall carries it
    LeapsTooFar,
    /// Faster than it can swim
    SwimsTooFast,
    /// As fast as ever while it eats, blocks, draws a bow or uses another item
    IgnoresItem,
    /// As fast as ever while it sneaks
    IgnoresSneaking,
    /// As fast as ever on soul sand, honey and slime, and in cobwebs and berry bushes
    IgnoresBlock,
    /// As fast in water or lava as on land
    IgnoresLiquid,
    /// Faster than an elytra goes
    GlidesTooFast,
    /// Higher from the ground than it can jump
    JumpsTooHigh,
    /// Upwards in the air
    Rises,
    /// Upwards along a wall that has nothing to climb
    Climbs,
    /// It does not fall, or too slowly
    Hovers,
    /// It hardly says anything while it stays in the air
    Hangs,
    /// It does not sink into water or lava below it
    WalksOnLiquid,
    /// It says that it stands somewhere, where nothing is, which would spare it the damage of a fall
    ClaimsGround,
    /// More movements than time passes for
    TooOften,
    /// What it steers is faster than it can be
    RidesTooFast,
    /// What it steers flies
    RideFlies,
}

macro_rules! events {
    ($($(#[$doc:meta])* $name:ident { $($(#[$field_doc:meta])* $field:ident: $type:ty),* $(,)? })*) => {
        $(
            $(#[$doc])*
            #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
            #[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
            pub struct $name {
                $($(#[$field_doc])* pub $field: $type,)*
            }

            impl From<$name> for Event {
                fn from(e: $name) -> Self {
                    Event::$name(e)
                }
            }

            impl EventType for $name {
                const KIND: EventKind = EventKind::$name;

                fn of(event: Event) -> Option<Self> {
                    match event {
                        Event::$name(e) => Some(e),
                        _ => None,
                    }
                }
            }
        )*

        /// Something that happens in an Instance.
        #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
        #[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
        #[serde(tag = "event", rename_all = "snake_case")]
        pub enum Event {
            $($(#[$doc])* $name($name),)*
        }

        impl Event {
            pub fn kind(&self) -> EventKind {
                match self {
                    $(Event::$name(_) => EventKind::$name,)*
                }
            }
        }

        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
        #[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
        #[serde(rename_all = "snake_case")]
        pub enum EventKind {
            $($name,)*
        }

        impl EventKind {
            pub const ALL: &[EventKind] = &[$(EventKind::$name,)*];
        }
    };
}

/// An event with its own type.
pub trait EventType: Clone + PartialEq + Into<Event> + 'static {
    const KIND: EventKind;

    fn of(event: Event) -> Option<Self>;
}

events! {
    /// A player breaks a block. Before and after.
    BlockBreak {
        player: Player,
        /// Not written for the first World. Since 1.1.
        #[serde(default, skip_serializing_if = "World::is_first")]
        world: World,
        dimension: Dimension,
        pos: BlockPos,
        block: Block,
    }

    /// A player places a block or empties a bucket. Before and after.
    BlockPlace {
        player: Player,
        /// Not written for the first World. Since 1.1.
        #[serde(default, skip_serializing_if = "World::is_first")]
        world: World,
        dimension: Dimension,
        /// Where the new block goes. Large blocks such as doors take up more than this.
        pos: BlockPos,
        /// The new block. Before it is placed, its properties are those of a fresh one.
        block: Block,
        hand: Hand,
    }

    /// A player clicks a block with the use button: a chest, a door, a lever, or any block with an
    /// item in the hand. Denying it also keeps the item from being used on the block. Before and after;
    /// afterwards only if the block or item did something.
    BlockUse {
        player: Player,
        /// Not written for the first World. Since 1.1.
        #[serde(default, skip_serializing_if = "World::is_first")]
        world: World,
        dimension: Dimension,
        pos: BlockPos,
        block: Block,
        hand: Hand,
        /// What is in that hand.
        item: Option<Item>,
    }

    /// A player presses the use button with an item in the hand, and no block or entity took the
    /// click. Before and after.
    ItemUse {
        player: Player,
        hand: Hand,
        item: Item,
    }

    /// A player presses the attack button at a block, which begins to dig it or breaks it at once, or at nothing: in the
    /// air or at something out of reach. Before only. Denied, the block is not dug. What hits an entity is an
    /// [`EntityAttack`]. Since 1.11.
    LeftClick {
        player: Player,
        /// Not written for the first World.
        #[serde(default, skip_serializing_if = "World::is_first")]
        world: World,
        dimension: Dimension,
        /// The block within reach.
        pos: Option<BlockPos>,
        block: Option<Block>,
        /// What is in the main hand.
        item: Option<Item>,
    }

    /// A player finishes eating or drinking. Before and after. Denied, nothing is used up and nothing happens. Since 1.8.
    ItemConsume {
        player: Player,
        hand: Hand,
        /// As it was before.
        item: Item,
    }

    /// A player lets go of a bow, fires a crossbow or throws a trident. Before and after. Denied, nothing flies and no
    /// arrow is used up. What is thrown at once, such as a snowball, is an [`ItemUse`]. Since 1.8.
    ItemShoot {
        player: Player,
        hand: Hand,
        /// The weapon.
        item: Item,
        /// How far a bow was drawn, from 0 to 1. Always 1 for the others.
        power: f32,
    }

    /// A player throws an item out of the inventory. Before and after. Denying it puts it back.
    ItemDrop {
        player: Player,
        item: Item,
    }

    /// A player clicks an entity with the use button. Before only.
    EntityUse {
        player: Player,
        entity: Entity,
        hand: Hand,
        item: Option<Item>,
    }

    /// A player hits an entity, another player among them. Before only.
    EntityAttack {
        player: Player,
        entity: Entity,
        /// What is in the main hand.
        item: Option<Item>,
    }

    /// Something other than a player dies. After only.
    EntityDeath {
        entity: Entity,
        /// The player who killed it.
        killer: Option<Player>,
    }

    /// A player gets hurt. Before and after. A `before` handler may change `amount`.
    PlayerDamage {
        player: Player,
        /// Half hearts, before armor and effects.
        amount: f32,
        /// Damage type such as `minecraft:fall`.
        cause: String,
        /// Who is behind it, such as the archer rather than the arrow.
        attacker: Option<Entity>,
    }

    /// A player dies. Before and after; before only since 1.8. Denied, they live on with half a heart where they are, and
    /// nobody hears of a death. A `before` handler has to look after what killed them: who stays in the void or in lava is
    /// about to die again soon.
    PlayerDeath {
        player: Player,
        cause: String,
        attacker: Option<Entity>,
    }

    /// A player comes back after dying. After only.
    PlayerRespawn {
        player: Player,
    }

    /// A player is in this Instance now: from outside, or from another Instance. After only.
    PlayerJoin {
        player: Player,
        /// Whether the player has never been in this Instance before.
        first_time: bool,
        /// The Instance the player came from.
        from: Option<String>,
    }

    /// A player left this Instance. After only.
    PlayerLeave {
        player: Player,
        /// The Instance the player went to; `None` when the player is gone.
        to: Option<String>,
    }

    /// A player says something. Before and after. A `before` handler may change `message` and `hidden`.
    Chat {
        player: Player,
        message: String,
        /// The server does not show it, because a plugin does so itself. It counts as said all the same, for the log and
        /// for those who hear of it afterwards. Since 1.8.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        hidden: bool,
    }

    /// A player runs any command. Before only.
    PlayerCommand {
        player: Player,
        /// Without the slash.
        line: String,
    }

    /// Something explodes. Before only. A handler may take positions out of `blocks` to spare them.
    Explosion {
        /// Not written for the first World. Since 1.1.
        #[serde(default, skip_serializing_if = "World::is_first")]
        world: World,
        dimension: Dimension,
        x: f64,
        y: f64,
        z: f64,
        /// The blocks that break.
        blocks: Vec<BlockPos>,
        source: Option<Entity>,
    }

    /// A player clicks an NPC of a World, made with `/npc`, in its file or saved by a plugin. Before and after. Denying
    /// it keeps its actions from happening. What a plugin only shows is not among these. Since 1.4.
    NpcClick {
        player: Player,
        /// Not written for the first World.
        #[serde(default, skip_serializing_if = "World::is_first")]
        world: World,
        name: String,
        click: Click,
    }

    /// A player clicks a hologram of a World that has actions or is `clickable`. Before and after. Denying it keeps
    /// its actions from happening. Since 1.4.
    HologramClick {
        player: Player,
        /// Not written for the first World.
        #[serde(default, skip_serializing_if = "World::is_first")]
        world: World,
        name: String,
        /// Counts from 1.
        page: u32,
        click: Click,
    }

    /// A player gets into another block: on foot, flying, swimming, or on something they or somebody else steer. Before
    /// and after. Denying it puts them back. Not for turning the head or moving within a block, nor for teleports,
    /// minecarts and whatever else the server moves. Since 1.6.
    PlayerMove {
        player: Player,
        /// Not written for the first World.
        #[serde(default, skip_serializing_if = "World::is_first")]
        world: World,
        dimension: Dimension,
        /// The block the feet were in.
        from: BlockPos,
        /// The block the feet get into.
        to: BlockPos,
    }

    /// A player is teleported within this Instance. Before and after. Denying it leaves them where they are; an ender
    /// pearl or chorus fruit is used up all the same. Not for coming back after dying, getting up from a bed or off
    /// something, nor when a World closes. Since 1.7.
    PlayerTeleport {
        player: Player,
        from: Position,
        to: Position,
        cause: TeleportCause,
    }

    /// A piston extends or retracts, with blocks or without. Before only. Denied, it stays as it is until something
    /// next to it changes. Since 1.6.
    PistonMove {
        /// Not written for the first World.
        #[serde(default, skip_serializing_if = "World::is_first")]
        world: World,
        dimension: Dimension,
        /// Where the piston is.
        pos: BlockPos,
        /// The piston, whose `facing` tells its direction.
        block: Block,
        /// It pushes; otherwise it pulls back.
        extends: bool,
        /// The blocks that move, where they are now.
        blocks: Vec<BlockPos>,
        /// Where they go, in the same order.
        to: Vec<BlockPos>,
        /// Blocks that break because they are in the way.
        breaks: Vec<BlockPos>,
    }

    /// Water or lava flows into another block. Before only. Denied, it stays out until something next to it changes.
    /// Since 1.6.
    LiquidFlow {
        /// Not written for the first World.
        #[serde(default, skip_serializing_if = "World::is_first")]
        world: World,
        dimension: Dimension,
        from: BlockPos,
        to: BlockPos,
        /// What is there now, and is washed away or filled.
        block: Block,
        /// The liquid as it will be there.
        liquid: Block,
    }

    /// Fire starts, spreads, or burns a block. Before only. Since 1.6.
    BlockFire {
        /// Not written for the first World.
        #[serde(default, skip_serializing_if = "World::is_first")]
        world: World,
        dimension: Dimension,
        /// Where the fire will be, or the block that burns.
        pos: BlockPos,
        /// What is there now.
        block: Block,
        /// The fire consumes `block`. Otherwise fire appears where there is air.
        burns: bool,
        cause: FireCause,
        /// The fire or lava it comes from.
        from: Option<BlockPos>,
        /// Who lit it.
        player: Option<Player>,
    }

    /// A player, or what they steer, moves in a way that the game does not allow: faster than they can run, up
    /// without a jump, or not down although nothing holds them. Before only. Denying it puts them back to where they
    /// last were in order, or with `ClaimsGround` lets them move on but fall as far as they do. Honest players get a few of these with a small `total`, because the server does not see
    /// everything that moves them. Since 1.9.
    ImpossibleMove {
        player: Player,
        /// What they steer, if anything.
        vehicle: Option<Entity>,
        from: Position,
        to: Position,
        what: Impossible,
        /// How many blocks this movement goes beyond what is possible. Upwards it is what it gains in height by it.
        beyond: f64,
        /// What has added up lately. Movements in order take 0.02 off each, and denying one leaves 0.25 at most. At most 100.
        /// With `ClaimsGround` it is how far they have fallen instead.
        total: f64,
    }

    /// A player presses or lets go of a key that moves them, also while they sit or are frozen. After. Since 1.13.
    PlayerInput {
        player: Player,
        forward: bool,
        back: bool,
        left: bool,
        right: bool,
        jump: bool,
        sneak: bool,
        sprint: bool,
    }

    /// A player presses the key that swaps both hands, which is F for most. Before: denied, nothing is swapped, so the key
    /// can do something else. Since 1.13.
    HandSwap {
        player: Player,
    }

    /// A mob is about to appear without anybody making it. Before only. Not for spawn eggs, commands, breeding, raids, mobs
    /// of structures, nor what a mob turns or splits into. Since 1.14.
    MobSpawn {
        /// Such as `minecraft:zombie`.
        kind: String,
        /// Where it will be.
        position: Position,
        cause: SpawnCause,
    }

    /// Something other than a player gets hurt: a mob, an armor stand, a boat or minecart, an item frame, a painting or an
    /// end crystal. Before only. Denied, nothing happens to it. Not for `/kill` and the void. Since 1.14.
    EntityDamage {
        entity: Entity,
        /// Half hearts, before armor and effects.
        amount: f32,
        /// Damage type such as `minecraft:arrow`.
        cause: String,
        /// Who is behind it, such as the archer rather than the arrow.
        attacker: Option<Entity>,
    }

    /// An entity changes a block without placing, digging or blowing it up: an enderman takes one, a zombie breaks a door, a
    /// sheep eats grass, a villager harvests, or somebody tramples farmland, a player among them. Before only. Since 1.14.
    EntityChangeBlock {
        /// Who shot, when a projectile does it. `None` when nobody did, such as with an arrow of a dispenser.
        entity: Option<Entity>,
        /// Not written for the first World.
        #[serde(default, skip_serializing_if = "World::is_first")]
        world: World,
        dimension: Dimension,
        pos: BlockPos,
        /// What is there now.
        block: Block,
    }
}

impl Event {
    /// The player it is about, who also hears why something was denied.
    pub fn player(&self) -> Option<PlayerId> {
        Some(match self {
            Event::BlockBreak(e) => e.player.id,
            Event::BlockPlace(e) => e.player.id,
            Event::BlockUse(e) => e.player.id,
            Event::ItemUse(e) => e.player.id,
            Event::LeftClick(e) => e.player.id,
            Event::ItemConsume(e) => e.player.id,
            Event::ItemShoot(e) => e.player.id,
            Event::ItemDrop(e) => e.player.id,
            Event::EntityUse(e) => e.player.id,
            Event::EntityAttack(e) => e.player.id,
            Event::PlayerDamage(e) => e.player.id,
            Event::PlayerDeath(e) => e.player.id,
            Event::PlayerRespawn(e) => e.player.id,
            Event::PlayerJoin(e) => e.player.id,
            Event::PlayerLeave(e) => e.player.id,
            Event::Chat(e) => e.player.id,
            Event::PlayerCommand(e) => e.player.id,
            Event::NpcClick(e) => e.player.id,
            Event::HologramClick(e) => e.player.id,
            Event::PlayerMove(e) => e.player.id,
            Event::ImpossibleMove(e) => e.player.id,
            Event::PlayerTeleport(e) => e.player.id,
            Event::PlayerInput(e) => e.player.id,
            Event::HandSwap(e) => e.player.id,
            Event::BlockFire(e) => e.player.as_ref()?.id,
            Event::EntityChangeBlock(e) => e.entity.as_ref()?.player.as_ref()?.id,
            Event::EntityDeath(_)
            | Event::Explosion(_)
            | Event::PistonMove(_)
            | Event::LiquidFlow(_)
            | Event::MobSpawn(_)
            | Event::EntityDamage(_) => return None,
        })
    }
}

impl EventKind {
    /// Whether handlers can be asked before it happens, and told after it did.
    pub fn phases(self) -> (bool, bool) {
        use EventKind::*;
        match self {
            BlockBreak | BlockPlace | BlockUse | ItemUse | ItemConsume | ItemShoot | ItemDrop | PlayerDamage | PlayerDeath | Chat | NpcClick
            | HologramClick | PlayerMove | PlayerTeleport => (true, true),
            LeftClick | EntityUse | EntityAttack | PlayerCommand | Explosion | PistonMove | LiquidFlow | BlockFire | ImpossibleMove | HandSwap | MobSpawn
            | EntityDamage | EntityChangeBlock => (true, false),
            EntityDeath | PlayerRespawn | PlayerJoin | PlayerLeave | PlayerInput => (false, true),
        }
    }

    pub fn has(self, phase: Phase) -> bool {
        let (before, after) = self.phases();
        if phase == Phase::Before { before } else { after }
    }
}

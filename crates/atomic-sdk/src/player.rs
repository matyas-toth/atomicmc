use crate::rt::{ask, tell};
use crate::{BossBar, GameMode, Item, Moved, Operation, Player, PlayerInfo, Position, Result, Target, Text, TransferError};
use atomic_plugin_api::Request;

/// What can be done with a [`Player`] who is in this Instance.
///
/// A [`Player`] is an id with a name, so it can be kept, stored and sent around. Whatever needs the player
/// themselves fails with [`Gone`](crate::ErrorCode::Gone) once they left the Instance.
pub trait PlayerExt {
    /// Where the player is and how they are.
    fn info(&self) -> Result<PlayerInfo>;

    /// A line in the chat of this player.
    fn tell(&self, text: impl Into<Text>);

    /// A line above the hotbar.
    fn action_bar(&self, text: impl Into<Text>);

    /// Large text in the middle of the screen, for three seconds and a half.
    fn title(&self, title: impl Into<Text>, subtitle: impl Into<Text>);

    /// The same with times of your own: how many ticks it comes up, stays and goes away. A countdown wants
    /// `[0, 25, 0]`. Since 1.8.
    fn title_for(&self, title: impl Into<Text>, subtitle: impl Into<Text>, ticks: [u32; 3]);

    /// Play a sound to this player only, such as `entity.experience_orb.pickup`.
    fn sound(&self, sound: &str);

    /// The same with a volume and a pitch, which goes from 0.5 to 2. Since 1.8.
    fn sound_at(&self, sound: &str, volume: f32, pitch: f32);

    /// Move the player within this Instance, also to another dimension or World.
    fn teleport(&self, to: Position) -> Result<()>;

    /// Send the player to a Service (`survival`) or a certain Instance (`survival/main`). The server checks bans,
    /// the whitelist, free places and private destinations as it does for `/instance`. A plugin of an Instance or
    /// Service also needs the destination under `transfers` in its configuration.
    ///
    /// The transfer begins at once. `.await` it in [`spawn`](crate::spawn) or
    /// [`run_async`](crate::Command::run_async) to learn how it went. After `Ok` the player is no longer in this
    /// Instance.
    fn transfer(&self, destination: &str) -> Operation<Moved, TransferError>;

    /// Like [`transfer`](Self::transfer), but the player arrives at this place instead of where the destination would put
    /// them. Fails with [`Unavailable`](TransferError::Unavailable) when the World of the place is not open there, and
    /// then the player stays where they are. Since 1.5.
    fn transfer_to(&self, destination: &str, place: Position) -> Operation<Moved, TransferError>;

    /// Bring the player to another one, wherever that one is: in this Instance, in another World, or in another Instance
    /// within reach of the plugin. Where the other one is counts at the moment of arrival. If they leave the Network
    /// first, this fails with [`TargetLeft`](TransferError::TargetLeft) and the player stays, or comes back to, where they
    /// were. For other Instances everything counts that counts for [`transfer`](Self::transfer). Since 1.5.
    fn teleport_to(&self, target: &Player) -> Operation<Moved, TransferError>;

    /// Whether the player has a permission in this Instance.
    fn has(&self, permission: &str) -> bool;

    fn kick(&self, reason: impl Into<Text>) -> Result<()>;

    fn set_gamemode(&self, mode: GameMode) -> Result<()>;

    /// Half hearts. 0 kills the player.
    fn set_health(&self, health: f32) -> Result<()>;

    /// From 0 to 20.
    fn set_food(&self, food: i32) -> Result<()>;

    /// Make them as somebody new: full health, food and breath, no effects, no fire and no cooldowns, and a fall begins
    /// anew. Items, experience and the place stay as they are. Fails with
    /// [`Unavailable`](crate::ErrorCode::Unavailable) for the dead, who have to respawn. Since 1.8.
    fn restore(&self) -> Result<()>;

    /// What the experience bar shows: the number, and how full it is, from 0 to 1. Since 1.8.
    fn set_experience(&self, level: i32, progress: f32) -> Result<()>;

    /// Keep the player from using an item such as `bow` for some ticks. The client draws it over the item. 0 ends it.
    /// Since 1.8.
    fn set_cooldown(&self, item: &str, ticks: u32) -> Result<()>;

    /// Keep the player where they are, or let them go. They can look around, but not walk, jump or fall: who is in the
    /// air stays there. It ends when they leave the Instance. Since 1.8.
    fn freeze(&self, on: bool) -> Result<()>;

    /// Begin to fly, as if they had pressed jump twice, or stop it. Fails with
    /// [`Unavailable`](crate::ErrorCode::Unavailable) outside creative and spectator mode, and when a spectator should
    /// stop. Who stands on the ground stops at once, so teleport them into the air right after it. Since 1.11.
    fn fly(&self, on: bool) -> Result<()>;

    /// While this player is connected, nobody else can join with their name, in no Instance. Otherwise the newest
    /// connection counts, and ends the one before it. Since 1.8.
    fn hold_name(&self, on: bool) -> Result<()>;

    /// The 41 slots of the player: 0–8 hotbar, 9–35 main part, 36–39 boots to helmet, 40 off hand.
    fn inventory(&self) -> Result<Vec<Option<Item>>>;

    /// What is in the main hand.
    fn held_item(&self) -> Result<Option<Item>>;

    /// The block the player looks at, up to `range` blocks away. `None` when there is only air. Since 1.3.
    fn looks_at(&self, range: f64) -> Result<Option<Target>>;

    /// Put something into one of the slots of [`inventory`](Self::inventory).
    fn set_slot(&self, slot: u8, item: Option<Item>) -> Result<()>;

    /// Replace everything the player has, in the order of [`inventory`](Self::inventory). Slots the list does not reach
    /// become empty, and so does what the mouse holds. Since 1.8.
    fn set_inventory(&self, items: Vec<Option<Item>>) -> Result<()>;

    /// How many of these items the inventory has room for.
    fn fits(&self, item: &Item) -> Result<u32>;

    /// Put items into the inventory. Gives back how many did not fit.
    fn give(&self, item: Item) -> Result<u32>;

    /// Take items away that have this id and all of this data, as many as `count`. Takes nothing and gives back
    /// `false` when there are not enough.
    fn take(&self, item: Item) -> Result<bool>;

    /// Show a list at the right edge of the screen, at most 15 lines. Only lines that changed are sent. It stays
    /// until it is replaced, cleared, or the player leaves the Instance.
    fn sidebar<T: Into<Text>>(&self, title: impl Into<Text>, lines: impl IntoIterator<Item = T>);

    fn clear_sidebar(&self);

    /// Show a bar at the top of the screen, or change the one of this name. Only what is different is sent. It stays until
    /// it is taken away, the player leaves the Instance, or the plugin stops. Since 1.12.
    fn boss_bar(&self, name: &str, bar: BossBar);

    fn clear_boss_bar(&self, name: &str);

    /// Close the [`Dialog`](crate::Dialog) the player has open. Since 1.12.
    fn close_dialog(&self);
}

impl PlayerExt for Player {
    fn info(&self) -> Result<PlayerInfo> {
        ask(&Request::Player { player: self.id })
    }

    fn tell(&self, text: impl Into<Text>) {
        tell(&Request::Tell { player: Some(self.id), text: text.into() });
    }

    fn action_bar(&self, text: impl Into<Text>) {
        tell(&Request::ActionBar { player: self.id, text: text.into() });
    }

    fn title(&self, title: impl Into<Text>, subtitle: impl Into<Text>) {
        let (title, subtitle) = (title.into(), subtitle.into());
        tell(&Request::Title { player: self.id, title, subtitle, fade_in: 10, stay: 50, fade_out: 10 });
    }

    fn title_for(&self, title: impl Into<Text>, subtitle: impl Into<Text>, ticks: [u32; 3]) {
        let (title, subtitle) = (title.into(), subtitle.into());
        let [fade_in, stay, fade_out] = ticks.map(|t| t.min(1_000_000) as i32);
        tell(&Request::Title { player: self.id, title, subtitle, fade_in, stay, fade_out });
    }

    fn sound(&self, sound: &str) {
        self.sound_at(sound, 1.0, 1.0);
    }

    fn sound_at(&self, sound: &str, volume: f32, pitch: f32) {
        tell(&Request::Sound { player: self.id, sound: sound.into(), volume, pitch });
    }

    fn teleport(&self, to: Position) -> Result<()> {
        ask(&Request::Teleport { player: self.id, to })
    }

    fn transfer(&self, destination: &str) -> Operation<Moved, TransferError> {
        Operation::start(&Request::Transfer { player: self.id, destination: destination.into(), at: None })
    }

    fn transfer_to(&self, destination: &str, place: Position) -> Operation<Moved, TransferError> {
        Operation::start(&Request::Transfer { player: self.id, destination: destination.into(), at: Some(place) })
    }

    fn teleport_to(&self, target: &Player) -> Operation<Moved, TransferError> {
        Operation::start(&Request::TeleportTo { player: self.id, target: target.id })
    }

    fn has(&self, permission: &str) -> bool {
        ask(&Request::HasPermission { player: self.id, permission: permission.into() }).unwrap_or(false)
    }

    fn kick(&self, reason: impl Into<Text>) -> Result<()> {
        ask(&Request::Kick { player: self.id, reason: reason.into() })
    }

    fn set_gamemode(&self, mode: GameMode) -> Result<()> {
        ask(&Request::SetGameMode { player: self.id, mode })
    }

    fn set_health(&self, health: f32) -> Result<()> {
        ask(&Request::SetHealth { player: self.id, health })
    }

    fn set_food(&self, food: i32) -> Result<()> {
        ask(&Request::SetFood { player: self.id, food })
    }

    fn restore(&self) -> Result<()> {
        ask(&Request::Restore { player: self.id })
    }

    fn set_experience(&self, level: i32, progress: f32) -> Result<()> {
        ask(&Request::SetExperience { player: self.id, level, progress })
    }

    fn set_cooldown(&self, item: &str, ticks: u32) -> Result<()> {
        ask(&Request::SetCooldown { player: self.id, item: item.into(), ticks })
    }

    fn freeze(&self, on: bool) -> Result<()> {
        ask(&Request::Freeze { player: self.id, on })
    }

    fn fly(&self, on: bool) -> Result<()> {
        ask(&Request::Fly { player: self.id, on })
    }

    fn hold_name(&self, on: bool) -> Result<()> {
        ask(&Request::HoldName { player: self.id, on })
    }

    fn inventory(&self) -> Result<Vec<Option<Item>>> {
        ask(&Request::Inventory { player: self.id })
    }

    fn held_item(&self) -> Result<Option<Item>> {
        let slot = self.info()?.held_slot as usize;
        Ok(self.inventory()?.into_iter().nth(slot).flatten())
    }

    fn looks_at(&self, range: f64) -> Result<Option<Target>> {
        ask(&Request::LookAt { player: self.id, range, fluids: false })
    }

    fn set_slot(&self, slot: u8, item: Option<Item>) -> Result<()> {
        ask(&Request::SetSlot { player: self.id, slot, item })
    }

    fn set_inventory(&self, items: Vec<Option<Item>>) -> Result<()> {
        ask(&Request::SetInventory { player: self.id, items })
    }

    fn fits(&self, item: &Item) -> Result<u32> {
        ask(&Request::Fits { player: self.id, item: item.clone() })
    }

    fn give(&self, item: Item) -> Result<u32> {
        ask(&Request::Give { player: self.id, item })
    }

    fn take(&self, item: Item) -> Result<bool> {
        let count = item.count;
        let taken: u32 = ask(&Request::Take { player: self.id, item, all_or_nothing: true })?;
        Ok(taken == count)
    }

    fn sidebar<T: Into<Text>>(&self, title: impl Into<Text>, lines: impl IntoIterator<Item = T>) {
        let lines = lines.into_iter().map(Into::into).collect();
        tell(&Request::Sidebar { player: self.id, title: title.into(), lines });
    }

    fn boss_bar(&self, name: &str, bar: BossBar) {
        tell(&Request::BossBar { player: self.id, name: name.into(), bar: Some(bar) });
    }

    fn clear_boss_bar(&self, name: &str) {
        tell(&Request::BossBar { player: self.id, name: name.into(), bar: None });
    }

    fn close_dialog(&self) {
        tell(&Request::CloseDialog { player: self.id });
    }

    fn clear_sidebar(&self) {
        tell(&Request::Sidebar { player: self.id, title: Text::default(), lines: Vec::new() });
    }
}

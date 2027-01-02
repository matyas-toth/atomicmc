use atomic_plugin_api::*;
use std::ops::{Deref, DerefMut};

/// An event that has not happened yet. It reads like the event itself; see each event for what may be changed.
pub struct Before<E> {
    event: E,
    changed: bool,
    denied: Option<Option<Text>>,
}

impl<E: EventType> Before<E> {
    pub(crate) fn new(event: E) -> Self {
        Self { event, changed: false, denied: None }
    }

    /// Keep it from happening, and show the player why above the hotbar. Handlers after this one are not asked.
    pub fn deny(&mut self, why: impl Into<Text>) {
        self.denied = Some(Some(why.into()));
    }

    /// Keep it from happening without a word.
    pub fn deny_silently(&mut self) {
        self.denied = Some(None);
    }

    pub fn is_denied(&self) -> bool {
        self.denied.is_some()
    }

    pub(crate) fn reply(self) -> EventReply {
        match self.denied {
            Some(message) => EventReply { deny: true, message, event: None },
            None => EventReply { event: self.changed.then(|| self.event.into()), ..EventReply::default() },
        }
    }
}

impl<E> Deref for Before<E> {
    type Target = E;
    fn deref(&self) -> &E {
        &self.event
    }
}

impl<E> DerefMut for Before<E> {
    fn deref_mut(&mut self) -> &mut E {
        self.changed = true;
        &mut self.event
    }
}

/// Events a plugin can hear of before they happen.
#[diagnostic::on_unimplemented(
    message = "`{Self}` cannot be denied: plugins only hear of it afterwards",
    note = "use `app.after::<{Self}>(...)`"
)]
pub trait CanBefore: EventType {}

/// Events a plugin can hear of after they happened.
#[diagnostic::on_unimplemented(
    message = "`{Self}` only exists before it happens",
    note = "use `app.before::<{Self}>(...)`"
)]
pub trait HasAfter: EventType {}

macro_rules! phases {
    ($phase:ident: $($name:ident)*) => { $(impl $phase for $name {})* };
}

phases!(CanBefore: BlockBreak BlockPlace BlockUse ItemUse ItemConsume ItemShoot ItemDrop PlayerDamage PlayerDeath Chat NpcClick HologramClick PlayerMove PlayerTeleport LeftClick EntityUse EntityAttack PlayerCommand Explosion PistonMove LiquidFlow BlockFire ImpossibleMove HandSwap MobSpawn EntityDamage EntityChangeBlock);
phases!(HasAfter: BlockBreak BlockPlace BlockUse ItemUse ItemConsume ItemShoot ItemDrop PlayerDamage Chat NpcClick HologramClick PlayerMove PlayerTeleport EntityDeath PlayerDeath PlayerRespawn PlayerJoin PlayerLeave PlayerInput);

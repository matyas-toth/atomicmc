//! Villagers and wandering traders: talking to them and what they offer.

use super::menus;
use super::mob_interact::R;
use crate::inventory::default_villager_offers;
use crate::mob_ai::WorldMob;
use crate::tenant::{TenantInner, TenantRuntime};
use atomic_protocol::packets::encode_merchant_offers;
use atomic_protocol::text::Text;

/// `onReputationEventFrom(ZOMBIE_VILLAGER_CURED)`
pub fn cured(_m: &mut WorldMob, _by: uuid::Uuid) {}

impl TenantRuntime {
    /// `Villager.mobInteract`, `WanderingTrader.mobInteract`
    pub(crate) fn use_villager(&self, g: &mut TenantInner, eid: i32, id: i32, _hand: u8) -> R {
        let Some(m) = g.mobs.iter_mut().find(|m| m.entity_id == id) else { return R::Pass };
        let title = Text::tr(format!("entity.minecraft.{}", m.def().name), vec![]);
        let offers = m.offers.get_or_insert_with(|| Box::new(default_villager_offers())).to_vec();
        self.open_menu(g, eid, menus::Kind::Merchant { eid: id, hint: 0, offers: offers.clone(), active: None }, &title);
        if let Some(p) = g.players.get(&eid) {
            let window = p.menu.as_ref().map_or(0, |m| m.id);
            let _ = p.tx.try_send(encode_merchant_offers(window, &offers, 1, 0, true, true, self.compression()));
        }
        R::Success
    }
}

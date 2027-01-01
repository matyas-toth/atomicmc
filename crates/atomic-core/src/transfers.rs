//! Players on their way to another Instance: who asks for it, where they arrive, and who chooses the Instance.
//!
//! The connection of a player carries a transfer out, so everything here is decided when it is their turn, by what is
//! true at that moment.

use crate::hypervisor::Hypervisor;
use crate::layout::{Instance, Routing};
use crate::permissions::Place;
use crate::plugins::{Return, refused};
use crate::tenant::{TenantInner, TenantRuntime};
use crate::worlds::config::Spot;
use crate::worlds::places::SpawnPlace;
use atomic_plugin_api::{Arrived, Moved, Player, PlayerId, Route, TeleportCause, TransferError};
use atomic_storage::AtomicStore;
use parking_lot::Mutex;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use uuid::Uuid;

/// Somebody should go to another Instance.
pub struct TransferRequest {
    /// A Service or an Instance.
    pub destination: String,
    /// Where they arrive, unless the destination decides that.
    pub at: Option<Arrival>,
    /// The plugin that waits for the outcome; the player hears it otherwise.
    pub answer: Option<Answer>,
    /// The Instance closes, so the player cannot stay.
    pub closing: bool,
}

impl TransferRequest {
    pub fn to(destination: impl Into<String>) -> Self {
        Self { destination: destination.into(), at: None, answer: None, closing: false }
    }
}

impl Drop for TransferRequest {
    /// The connection ended before anything came of it.
    fn drop(&mut self) {
        if let Some(answer) = self.answer.take() {
            answer.send(Err(TransferError::PlayerLeft));
        }
    }
}

/// Where somebody arrives.
#[derive(Clone, Debug)]
pub enum Arrival {
    Place(SpawnPlace),
    /// Where this player is by then. With `anywhere`, also in another Instance than the one of the request.
    Player {
        id: Uuid,
        anywhere: bool,
    },
}

impl TenantInner {
    /// The place as it is in this moment.
    pub(crate) fn arrival_at(&self, at: &Arrival) -> Result<SpawnPlace, TransferError> {
        match at {
            Arrival::Place(place) if self.worlds.has(place.dim.world) => Ok(*place),
            Arrival::Place(_) => Err(TransferError::Unavailable),
            Arrival::Player { id, .. } => {
                let p = self.players.values().find(|p| p.uuid == *id).ok_or(TransferError::TargetLeft)?;
                Ok(SpawnPlace { dim: p.dimension, at: Spot { x: p.x, y: p.y, z: p.z, yaw: p.yaw, pitch: p.pitch } })
            }
        }
    }
}

impl TenantRuntime {
    /// Bring somebody who is here already to a place here.
    pub(crate) fn bring_to(&self, g: &mut TenantInner, eid: i32, at: &Arrival) -> Result<Moved, TransferError> {
        let place = g.arrival_at(at)?;
        if !self.may_teleport(g, eid, place.dim, place.at, TeleportCause::Plugin) {
            return Err(TransferError::Denied);
        }
        self.send_to(g, eid, place);
        Ok(Moved { to: self.address().unwrap_or_default() })
    }
}

/// Whoever waits for the outcome of a transfer.
pub enum Answer {
    One(Return),
    /// One of a group, by number.
    Of(Arc<Group>, usize),
}

impl Answer {
    pub(crate) fn send(self, result: Result<Moved, TransferError>) {
        match self {
            Self::One(back) => back.send(result.map(|m| serde_json::to_value(m).unwrap_or_default()).map_err(refused)),
            Self::Of(group, i) => group.arrived(i, result),
        }
    }

    pub(crate) fn group(&self) -> Option<&Arc<Group>> {
        match self {
            Self::One(_) => None,
            Self::Of(group, _) => Some(group),
        }
    }
}

/// Players who go to the same Instance.
pub struct Group {
    who: Vec<(Uuid, String)>,
    /// Chosen by the first of them for all.
    chosen: tokio::sync::OnceCell<Result<Arc<Instance>, TransferError>>,
    outcome: Mutex<(Vec<Option<Result<Moved, TransferError>>>, Option<Return>)>,
}

impl Group {
    pub(crate) fn new(who: Vec<(Uuid, String)>, back: Return) -> Arc<Self> {
        let outcome = Mutex::new((vec![None; who.len()], Some(back)));
        Arc::new(Self { who, chosen: Default::default(), outcome })
    }

    fn arrived(&self, i: usize, result: Result<Moved, TransferError>) {
        let mut outcome = self.outcome.lock();
        outcome.0[i] = Some(result);
        if outcome.0.iter().any(Option::is_none) {
            return;
        }
        let Some(back) = outcome.1.take() else { return };
        let results = std::mem::take(&mut outcome.0).into_iter().flatten();
        let all: Vec<Arrived> =
            self.who.iter().zip(results).map(|((id, _), result)| Arrived { player: PlayerId(*id), result }).collect();
        back.send(serde_json::to_value(all).map_err(Into::into));
    }

    /// The Instance for everybody, if it has room for them.
    async fn choose(
        &self,
        hv: &Arc<Hypervisor>,
        destination: &str,
        from: Option<String>,
    ) -> Result<Arc<Instance>, TransferError> {
        let choose = || async {
            let next = hv.route(destination, &self.who, from).await?;
            let new = self
                .who
                .iter()
                .filter(|(id, _)| hv.instance_of(*id).is_none_or(|there| there != next.storage_id))
                .count();
            if hv.crowd(&next) + new > usize::from(next.max_players) {
                return Err(TransferError::Full);
            }
            Ok(next)
        };
        self.chosen.get_or_init(choose).await.clone()
    }
}

impl Hypervisor {
    /// Everybody in an Instance and on the way into it.
    pub(crate) fn crowd(&self, instance: &Instance) -> usize {
        let id = AtomicStore::tenant_hash(&instance.storage_id);
        self.active_tenants
            .get(&id)
            .map_or(0, |tenant| tenant.online_players() + tenant.joining.load(Ordering::Relaxed))
    }

    /// The `storage_id` of the Instance somebody is in.
    fn instance_of(&self, player: Uuid) -> Option<String> {
        self.layout.as_ref()?.plugins.find_player(player).map(|room| room.id.clone())
    }

    /// The Instance behind an address, for players who may go to those that are open to the first of them.
    pub(crate) async fn route(
        &self,
        address: &str,
        who: &[(Uuid, String)],
        from: Option<String>,
    ) -> Result<Arc<Instance>, TransferError> {
        let layout = self.layout.as_ref().ok_or(TransferError::Unavailable)?;
        let now = layout.now();
        let handler = match now.services.get(address).map(|s| &s.routing) {
            Some(Routing::Plugin { plugin, handler }) => Some((plugin.clone(), handler.clone())),
            _ => None,
        };
        let Some((plugin, handler)) = handler else {
            let player = who.first().map(|p| p.0).unwrap_or_default();
            let found =
                layout.route(address, |i| self.crowd(i), |service, name, i| layout.open_to(player, service, name, i));
            return found.ok_or(TransferError::Unknown);
        };
        let players = who.iter().map(|(id, name)| Player { id: PlayerId(*id), name: name.clone() }).collect();
        let ask = Route { service: address.into(), players, from };
        let (layout, service) = (layout.clone(), address.to_string());
        // It may take its time and has a thread for that.
        let chosen = tokio::task::spawn_blocking(move || {
            let answer = layout.ask_router(&plugin, &handler, ask);
            let name =
                answer.inspect_err(|e| tracing::error!("[{plugin}] router {handler} of {service}: {e}")).ok()??;
            let name = name.strip_prefix(&format!("{service}/")).unwrap_or(&name).to_string();
            // Of this moment: the router may have made it just now.
            let found = layout.now().services.get(&service)?.instances.get(&name).cloned();
            if found.is_none() {
                tracing::error!("[{plugin}] router {handler}: there is no Instance {service}/{name}");
            }
            found
        });
        chosen.await.ok().flatten().ok_or(TransferError::Unavailable)
    }

    /// The Instance for somebody who joins the Network, by its id: in the entry Service, unless a plugin said `to`.
    pub(crate) async fn entry_host(&self, raw_host: &str, player: Uuid, name: &str, to: Option<String>) -> Result<String, TransferError> {
        let Some(layout) = &self.layout else { return Ok(raw_host.to_owned()) };
        let entry = match to.filter(|_| layout.network) {
            Some(to) => to.to_ascii_lowercase(),
            None => layout.now().entry_service.clone(),
        };
        self.route(&entry, &[(player, name.to_owned())], None).await.map(|instance| instance.storage_id.clone())
    }

    /// The Instance a transfer goes to, as things are now.
    pub(crate) async fn destination(
        self: &Arc<Self>,
        wanted: &TransferRequest,
        player: Uuid,
        name: &str,
        from: Option<String>,
    ) -> Result<Arc<Instance>, TransferError> {
        if let Some(Arrival::Player { id, anywhere }) = &wanted.at {
            let layout = self.layout.as_ref().ok_or(TransferError::Unavailable)?;
            let place: Arc<Place> = layout.plugins.find_player(*id).ok_or(TransferError::TargetLeft)?.place();
            if !anywhere && place.address() != wanted.destination {
                return Err(TransferError::TargetLeft);
            }
            return layout.instance(&place.id).ok_or(TransferError::Unknown);
        }
        match wanted.answer.as_ref().and_then(Answer::group) {
            Some(group) => group.choose(self, &wanted.destination, from).await,
            None => self.route(&wanted.destination, &[(player, name.to_owned())], from).await,
        }
    }
}

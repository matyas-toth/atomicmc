//! What players wear: the skin they chose with `/skin`, the one of their account, or the one of the account with their
//! name if nobody asked Mojang who they are.
//!
//! Every choice is a file in `state/skins/players`. Finding skins is the work of [`skins`].

use crate::layout::Layout;
use crate::messages::{Message, Name, say};
use crate::scene::skins::{self, Skin, Want};
use crate::tenant::{TenantInner, TenantRuntime};
use crate::vanilla::player_sync::{list_players, mark_sent, spawn_info};
use crate::worlds::make::Say;
use atomic_protocol::ids::play_cb;
use atomic_protocol::packets::{
    ProfileProperties, encode_change_difficulty, encode_player_info_remove, encode_respawn, encode_set_passengers,
};
use atomic_protocol::types::build_packet;
use parking_lot::Mutex;
use rustc_hash::FxHashMap;
use serde::{Deserialize, Serialize};
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Weak};
use std::time::{Duration, Instant};
use tokio::sync::oneshot;
use uuid::Uuid;

const TEXTURES: &str = "textures";
/// The skin of a name is asked for again when somebody comes in after this time.
const FRESH: Duration = Duration::from_secs(3600);
/// Nobody waits longer for their skin than this. If it is found later, they have it the next time.
const LONGEST_WAIT: Duration = Duration::from_secs(2);
/// How long until somebody can change their skin again. mineskin.org only makes some in an hour for the whole server.
const REST: Duration = Duration::from_secs(10);
const REST_AFTER_IMAGE: Duration = Duration::from_secs(60);
/// Longer than finding a skin can take.
const FORGOTTEN: Duration = Duration::from_secs(1200);

/// `[skins]` in `server.toml` or `network.toml`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    /// Whoever comes in without a skin gets that of the account with their name.
    pub on_join: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self { on_join: true }
    }
}

impl fmt::Display for Settings {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "(on_join {})", self.on_join)
    }
}

/// The last change of somebody. A skin that is found after another change is not worn.
struct Change {
    number: u64,
    at: Instant,
    rest: Duration,
}

static CHANGES: LazyLock<Mutex<FxHashMap<Uuid, Change>>> = LazyLock::new(Mutex::default);

/// The number of a new change, or how many seconds are left until there can be one.
fn begin(changes: &mut FxHashMap<Uuid, Change>, id: Uuid, rest: Duration, now: Instant) -> Result<u64, u64> {
    let last = changes.get(&id);
    let left = last.map_or(Duration::ZERO, |c| (c.at + c.rest).saturating_duration_since(now));
    if !left.is_zero() {
        return Err(left.as_millis().div_ceil(1000) as u64);
    }
    let number = last.map_or(0, |c| c.number + 1);
    changes.retain(|_, c| now.saturating_duration_since(c.at) < FORGOTTEN);
    changes.insert(id, Change { number, at: now, rest });
    Ok(number)
}

fn file(root: &Path, id: Uuid) -> PathBuf {
    root.join("state/skins/players").join(format!("{id}.json"))
}

fn chosen(root: &Path, id: Uuid) -> Option<Skin> {
    let file = file(root, id);
    let text = std::fs::read(&file).ok()?;
    serde_json::from_slice(&text).map_err(|e| tracing::warn!("{} is no skin: {e}", file.display())).ok()
}

/// Whether the name of somebody says what they wear: they have no skin, and nobody asked Mojang who they are. Ids that
/// Mojang gave are of version 4.
fn goes_by_name(layout: &Layout, id: Uuid, name: &str, own: &ProfileProperties) -> bool {
    layout.now().skins.on_join
        && id.get_version_num() != 4
        && crate::conn::valid_player_name(name)
        && own.iter().all(|p| p.0 != TEXTURES)
}

/// What somebody looks like, as far as it is known without asking anybody. `own` came with their login.
pub(crate) fn worn(layout: &Layout, id: Uuid, name: &str, own: &ProfileProperties) -> ProfileProperties {
    let by_name = || skins::known(&layout.root, name, false).filter(|_| goes_by_name(layout, id, name, own));
    let Some(skin) = chosen(&layout.root, id).map(Arc::new).or_else(by_name) else { return own.clone() };
    let others = own.iter().filter(|p| p.0 != TEXTURES).cloned();
    others.chain([(TEXTURES.into(), skin.value.clone(), Some(skin.signature.clone()))]).collect()
}

/// A skin that is being looked for while somebody comes in.
pub(crate) struct Search {
    found: oneshot::Receiver<()>,
    until: tokio::time::Instant,
}

impl Search {
    pub(crate) async fn wait(self) {
        let _ = tokio::time::timeout_at(self.until, self.found).await;
    }
}

/// Begin to look for the skin of somebody who comes in, if they need one. Afterwards [`worn`] knows it.
pub(crate) fn look_for(layout: &Layout, id: Uuid, name: &str, own: &ProfileProperties) -> Option<Search> {
    if !goes_by_name(layout, id, name, own) || file(&layout.root, id).exists() {
        return None;
    }
    let (tell, found) = oneshot::channel();
    let done = move |_| {
        let _ = tell.send(());
    };
    skins::find(&layout.root, name, false, Want::Within(FRESH), Box::new(done));
    Some(Search { found, until: tokio::time::Instant::now() + LONGEST_WAIT })
}

/// Show what somebody wears by now, in whatever Instance they are.
fn dress(layout: &Layout, id: Uuid) {
    let Some(server) = layout.server.get().and_then(Weak::upgrade) else { return };
    let all: Vec<Arc<TenantRuntime>> = server.active_tenants.iter().map(|t| t.value().clone()).collect();
    for t in all {
        let g = &mut *t.inner.lock();
        let eid = g.players.values().find(|p| p.uuid == id).map(|p| p.entity_id);
        if let Some(eid) = eid {
            t.show_worn(g, eid);
        }
    }
}

impl TenantRuntime {
    /// `/skin`
    pub(crate) fn skin_command(
        &self,
        g: &mut TenantInner,
        eid: i32,
        typed: &str,
        say: Say,
    ) -> Result<Vec<Message>, Message> {
        let (Some(home), Some(p)) = (&self.home, g.players.get(&eid)) else { return Err("Not here".into()) };
        let (layout, id, name) = (home.layout.clone(), p.uuid, p.username.clone());
        let typed = typed.trim();
        let typed = typed.strip_prefix("url ").map_or(typed, str::trim);
        let clear = typed == "clear";
        if typed == "url" {
            return Err(say!("The address of an image is missing: `/skin url <address>`"));
        }
        let (source, slim) = typed.strip_suffix(" slim").map_or((typed, false), |s| (s.trim(), true));
        let image = skins::is_address(source);
        if skins::check(source).is_err() {
            return Err(say!(
                "A skin is the name of a player or the address of an image such as https://…/skin.png, not {}",
                Name(source)
            ));
        }
        let own = file(&layout.root, id);
        if clear && !own.exists() {
            return Err("You have not chosen a skin".into());
        }
        let rest = if image { REST_AFTER_IMAGE } else { REST };
        let number = begin(&mut CHANGES.lock(), id, rest, Instant::now()).map_err(|left| {
            let unit = if left == 1 { "second" } else { "seconds" };
            say!("You changed your skin a moment ago. Try again in {} {}", left.to_string(), unit)
        })?;
        if clear {
            std::fs::remove_file(&own).map_err(|e| Message::from(format!("The skin cannot be taken off: {e}")))?;
            if goes_by_name(&layout, id, &name, &g.players[&eid].profile) {
                // Nobody asked for it while they wore another one.
                let root = layout.root.clone();
                skins::find(&root, &name, false, Want::Within(FRESH), Box::new(move |_| dress(&layout, id)));
            } else {
                self.show_worn(g, eid);
            }
            return Ok(vec!["You have your usual skin again".into()]);
        }
        let root = layout.root.clone();
        let done = move |found: Result<Arc<Skin>, String>| {
            {
                // Held until the file is there, so that a later change comes later.
                let changes = CHANGES.lock();
                if changes.get(&id).is_none_or(|c| c.number != number) {
                    return;
                }
                if let Err(why) = found.and_then(|skin| skins::write(&own, &skin)) {
                    return say(say!("Your skin stays as it was: {}", why).error());
                }
            }
            dress(&layout, id);
            say("You wear it now".into());
        };
        skins::find(&root, source, slim, if image { Want::Known } else { Want::Recent }, Box::new(done));
        Ok(vec![if image {
            "Asking mineskin.org to make a skin of this image …".into()
        } else {
            say!("Looking for the skin of {} …", Name(source))
        }])
    }

    /// Show everybody what a player wears, if that is something else by now.
    fn show_worn(&self, g: &mut TenantInner, eid: i32) {
        let (Some(home), Some(p)) = (&self.home, g.players.get_mut(&eid)) else { return };
        let now = worn(&home.layout, p.uuid, &p.username, &p.profile);
        if now == p.properties {
            return;
        }
        p.properties = now;
        let (id, here) = (p.uuid, !p.vitals.is_dead && !p.won);
        let comp = self.compression();
        // Clients keep the skin of a profile they know, and that of a body they see.
        let gone = encode_player_info_remove(&[id], comp);
        let listed = list_players(self, std::iter::once(&g.players[&eid]), comp);
        let visible = g.features().player_visibility;
        for p in g.players.values().filter(|p| visible || p.entity_id == eid) {
            let _ = p.tx.try_send(gone.clone());
            let _ = p.tx.try_send(listed.clone());
        }
        if here {
            self.make_body_anew(g, eid);
        }
        for who in self.pair_again(g, eid) {
            self.hold_on(g, who, eid);
        }
    }

    /// What a client has to hear again about a player whose body is new: the leads in their hand, and who looks through
    /// their eyes.
    fn hold_on(&self, g: &TenantInner, who: i32, eid: i32) {
        let p = &g.players[&who];
        for led in g.led_by(eid).into_iter().filter(|l| p.tracks(*l)) {
            let _ = p.tx.try_send(self.link_packet(led, eid));
        }
        let camera = if who == eid { p.camera } else { p.camera.filter(|c| *c == eid) };
        if let Some(camera) = camera {
            let _ = p.tx.try_send(build_packet(play_cb::SET_CAMERA, self.compression(), |w| w.write_varint(camera)));
        }
    }

    /// The client of a player makes its own body again, where it is and with everything it has. It keeps the chunks and
    /// all other entities, because the dimension is the same.
    fn make_body_anew(&self, g: &mut TenantInner, eid: i32) {
        let comp = self.compression();
        // The client closes it without a word.
        self.close_menu(g, eid, true, false);
        let p = &g.players[&eid];
        let dim = p.dimension;
        /// Attributes and entity data.
        const KEEP: u8 = 3;
        let info = spawn_info(g, dim, p.gamemode, p.prev_gamemode, p.last_death, p.portal_cooldown);
        let mut out = vec![encode_respawn(&info, KEEP, comp), encode_change_difficulty(g.difficulty(dim), false, comp)];
        out.extend(self.permission_packets(g, p));
        out.extend(self.level_info(g, dim));
        let Some(p) = g.players.get_mut(&eid) else { return };
        let (at, look) = ([p.x, p.y, p.z], (p.yaw, p.pitch));
        out.push(crate::vanilla::player_move::teleport_packet(p, at, look, 0, comp));
        p.use_item_start_tick = None;
        p.vitals.sent_health.1 = -1;
        p.vitals.dirty_xp = true;
        // NPCs may wear the skin of whoever looks.
        p.scene.gone = true;
        let p = &g.players[&eid];
        out.push(p.abilities(comp));
        out.extend(self.player_info(g, p, true));
        for v in [Some(eid), p.riding_vehicle].into_iter().flatten() {
            let riders = g.riding.passengers(v);
            if !riders.is_empty() {
                out.push(encode_set_passengers(v, riders, comp));
            }
        }
        for packet in out {
            let _ = p.tx.try_send(packet);
        }
        self.hold_on(g, eid, eid);
        if let Some(p) = g.players.get_mut(&eid) {
            mark_sent(p);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_change_needs_rest_and_the_last_one_counts() {
        let (mut all, now) = (FxHashMap::default(), Instant::now());
        let (alice, bob) = (Uuid::from_u128(1), Uuid::from_u128(2));
        let mut at = |who, s| begin(&mut all, who, REST, now + Duration::from_secs(s));
        assert_eq!(at(alice, 0), Ok(0));
        assert_eq!((at(alice, 3), at(bob, 3)), (Err(7), Ok(0)));
        assert_eq!(at(alice, 10), Ok(1));
        // Everybody who did nothing for long is forgotten.
        assert_eq!(at(bob, 5000), Ok(1));
        assert_eq!(all.len(), 1);
    }
}

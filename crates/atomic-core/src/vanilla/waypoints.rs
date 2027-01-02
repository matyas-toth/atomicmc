//! `ServerWaypointManager`: where the locator bar points.

use super::attributes::{self as at, AttrHolder};
use super::living::player_attributes;
use crate::tenant::{ConnectedPlayer, TenantInner, TenantRuntime};
use atomic_protocol::ids::play_cb;
use atomic_protocol::types::{build_packet, PacketWriter};
use atomic_world::ChunkPos;
use rustc_hash::{FxHashMap, FxHashSet};
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq)]
enum Shown {
    Block([i32; 3]),
    Chunk(i32, i32),
    Angle(f32),
}

/// What a client currently shows for another player.
#[derive(Debug, Clone, Copy)]
pub struct Waypoint {
    receiver: i32,
    source: i32,
    uuid: Uuid,
    shown: Shown,
}

/// Colour and style of a waypoint (`Waypoint.Icon`).
pub type Icon = (Option<u32>, Option<String>);

const TRACK: i32 = 0;
const UNTRACK: i32 = 1;
const UPDATE: i32 = 2;

fn distance(a: &ConnectedPlayer, b: &ConnectedPlayer) -> f64 {
    ((a.x - b.x).powi(2) + (a.y - b.y).powi(2) + (a.z - b.z).powi(2)).sqrt()
}

/// How far a player is seen, and how far they see others.
fn ranges(p: &ConnectedPlayer) -> [f64; 2] {
    let own = player_attributes(p);
    ["waypoint_transmit_range", "waypoint_receive_range"]
        .map(|name| at::attr_id(name).map_or(0.0, |id| at::compute_value(AttrHolder::Player, id, at::get(&own, id))))
}

/// `doesSourceIgnoreReceiver`, negated. `range` is the shorter one of what `source` sends and
/// `receiver` gets.
fn visible(source: &ConnectedPlayer, receiver: &ConnectedPlayer, range: f64) -> bool {
    if receiver.gamemode == 3 {
        return source.vitals.death_time < 20;
    }
    source.gamemode != 3
        && source.vitals.death_time < 20
        && receiver.vitals.death_time < 20
        && distance(source, receiver) < range
}

/// `makeWaypointConnectionWith`
fn show(s: &ConnectedPlayer, r: &ConnectedPlayer) -> Shown {
    if distance(s, r) as f32 > 332.0 {
        // Vec3.rotateClockwise90: (-z, x)
        let (x, z) = (r.x - s.x, r.z - s.z);
        return Shown::Angle(crate::mob::atan2(x, -z) as f32);
    }
    let c = ChunkPos::from_block(s.x.floor() as i32, s.z.floor() as i32);
    let sent = r.loaded_chunks.contains(&c) && !r.chunk_sender.waiting.contains(&c) && !r.chunk_sender.pending.contains(&c);
    if sent {
        Shown::Block([s.x.floor() as i32, s.y.floor() as i32, s.z.floor() as i32])
    } else {
        Shown::Chunk(c.x, c.z)
    }
}

impl TenantRuntime {
    /// `WaypointCommand.mutateIcon`: the waypoint goes and comes back.
    pub(crate) fn change_waypoint(&self, g: &mut TenantInner, eid: i32, f: impl FnOnce(&mut Icon)) {
        let Some(p) = g.players.get_mut(&eid) else { return };
        f(p.locator.get_or_insert_with(Default::default));
        let gone: Vec<Waypoint> = g.waypoints.iter().filter(|w| w.source == eid).copied().collect();
        g.waypoints.retain(|w| w.source != eid);
        g.waypoint_ends.retain(|w| w.0 != eid);
        for w in gone {
            if let Some(r) = g.players.get(&w.receiver) {
                let _ = r.tx.try_send(build_packet(play_cb::WAYPOINT, self.compression(), |b: &mut PacketWriter| {
                    b.write_varint(UNTRACK);
                    b.write_bool(true);
                    b.write_uuid(w.uuid);
                    b.write_str("minecraft:default");
                    b.write_bool(false);
                    b.write_varint(0);
                }));
            }
        }
    }

    /// Bring everyone's locator bar up to date, once per tick.
    pub(crate) fn sync_waypoints(&self, g: &mut TenantInner) {
        if g.players.len() < 2 && g.waypoints.is_empty() {
            return;
        }
        let comp = self.compression();
        let send = |r: &ConnectedPlayer, op: i32, uuid: Uuid, style: Option<&str>, color: Option<u32>, shown: Option<Shown>| {
            let _ = r.tx.try_send(build_packet(play_cb::WAYPOINT, comp, |w: &mut PacketWriter| {
                w.write_varint(op);
                w.write_bool(true);
                w.write_uuid(uuid);
                w.write_str(style.unwrap_or("minecraft:default"));
                w.write_bool(color.is_some());
                if let Some(c) = color {
                    [16, 8, 0].iter().for_each(|s| w.write_u8((c >> s) as u8));
                }
                match shown {
                    None => w.write_varint(0),
                    Some(Shown::Block(p)) => {
                        w.write_varint(1);
                        p.iter().for_each(|v| w.write_varint(*v));
                    }
                    Some(Shown::Chunk(x, z)) => {
                        w.write_varint(2);
                        w.write_varint(x);
                        w.write_varint(z);
                    }
                    Some(Shown::Angle(a)) => {
                        w.write_varint(3);
                        w.write_f32(a);
                    }
                }
            }));
        };
        let color = |p: &ConnectedPlayer| {
            if let Some(c) = p.locator.as_ref().and_then(|l| l.0) {
                return Some(c);
            }
            let t = g.state.team_of(&p.username)?;
            let c = *super::server_state::FORMAT_COLORS.get(t.color as usize)?;
            Some(if c == 0 { 0x303030 } else { c })
        };
        // Connections are looked at when either end moves or (dis)appears from the bar.
        let state = |p: &ConnectedPlayer| {
            let hidden = p.pose == 5 || p.vitals.effects.has(crate::combat::effect_id::INVISIBILITY) || p.vitals.death_time >= 20;
            ([p.x.to_bits(), p.y.to_bits(), p.z.to_bits()], hidden, p.dimension)
        };
        let mut seen: Vec<(i32, _)> = Vec::new();
        for p in g.players.values() {
            seen.push((p.entity_id, state(p)));
        }
        // Both are in the order of the players.
        let same = seen.len() == g.waypoint_ends.len() && seen.iter().zip(&g.waypoint_ends).all(|(a, b)| a.0 == b.0);
        let was: FxHashMap<i32, _> = if same { FxHashMap::default() } else { g.waypoint_ends.iter().copied().collect() };
        let stayed = |i: usize, s: &(i32, _)| if same { g.waypoint_ends[i].1 == s.1 } else { was.get(&s.0) == Some(&s.1) };
        let moved: FxHashSet<i32> = seen.iter().enumerate().filter(|(i, s)| !stayed(*i, s)).map(|(_, s)| s.0).collect();
        g.waypoint_ends = seen;
        // Without a move everything stays as it is, but whoever left still goes.
        let range: FxHashMap<i32, [f64; 2]> =
            if moved.is_empty() { FxHashMap::default() } else { g.players.iter().map(|(id, p)| (*id, ranges(p))).collect() };
        let mut old: Vec<Option<Waypoint>> = std::mem::take(&mut g.waypoints).into_iter().map(Some).collect();
        let place: FxHashMap<(i32, i32), usize> =
            old.iter().enumerate().filter_map(|(i, w)| w.map(|w| ((w.receiver, w.source), i))).collect();
        let mut now = Vec::with_capacity(old.len());
        for r in g.players.values() {
            let on = g.rules(r.dimension).get_bool(super::gamerules::rule::LOCATOR_BAR);
            for s in g.players.values() {
                if s.entity_id == r.entity_id || s.dimension != r.dimension {
                    continue;
                }
                let known = place.get(&(r.entity_id, s.entity_id)).and_then(|i| old[*i].take());
                let idle = !moved.contains(&r.entity_id) && !moved.contains(&s.entity_id);
                if on && idle {
                    now.extend(known);
                    continue;
                }
                if !on || !visible(s, r, range[&s.entity_id][0].min(range[&r.entity_id][1])) {
                    if known.is_some() {
                        send(r, UNTRACK, s.uuid, None, None, None);
                    }
                    continue;
                }
                let shown = show(s, r);
                let op = match known.map(|k| (k.shown, shown)) {
                    Some((a, b)) if a == b => None,
                    Some((Shown::Angle(a), Shown::Angle(b))) if (a - b).abs() <= 0.008_726_646 => {
                        now.extend(known);
                        continue;
                    }
                    Some((Shown::Angle(_), Shown::Angle(_))) => Some(UPDATE),
                    Some((Shown::Block(a), Shown::Block(b))) if (0..3).map(|i| (a[i] - b[i]).abs()).sum::<i32>() <= 1 => Some(UPDATE),
                    Some((Shown::Chunk(a, b), Shown::Chunk(c, d))) if (a - c).abs().max((b - d).abs()) <= 1 => Some(UPDATE),
                    _ => Some(TRACK),
                };
                if let Some(op) = op {
                    send(r, op, s.uuid, s.locator.as_ref().and_then(|l| l.1.as_deref()), color(s), Some(shown));
                }
                now.push(Waypoint { receiver: r.entity_id, source: s.entity_id, uuid: s.uuid, shown });
            }
        }
        for w in old.into_iter().flatten() {
            if let Some(r) = g.players.get(&w.receiver) {
                send(r, UNTRACK, w.uuid, None, None, None);
            }
        }
        g.waypoints = now;
    }
}

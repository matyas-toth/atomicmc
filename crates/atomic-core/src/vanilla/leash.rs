//! Leads (`Leashable`, `LeashFenceKnotEntity`, `LeadItem`). Who is on whose lead is a side table of
//! the tenant like riding: animals without one know nothing about it.

use super::entity_nbt::uuid_tag;
use super::mob_interact::R;
use super::nbt::{Compound, Tag};
use crate::mob_ai::VehicleKind;
use crate::tenant::{TenantInner, TenantRuntime};
use atomic_protocol::ids::play_cb;
use atomic_protocol::items::{item_name, ItemStack};
use atomic_protocol::types::{build_packet, BlockPos};
use atomic_world::vredstone::tagged;
use atomic_world::Dimension;
use rustc_hash::FxHashMap;
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Holder {
    Entity(i32),
    /// From NBT, until the holder is found again.
    Saved(Uuid),
    SavedKnot(BlockPos),
}

#[derive(Debug, Clone)]
pub struct Leash {
    pub holder: Holder,
    /// `angularMomentum`
    spin: f64,
    /// Where both ends were a tick ago, for how fast they move and for a lead that falls.
    was: [f64; 3],
    holder_was: [f64; 3],
    ticks: u32,
}

pub type Leashes = FxHashMap<i32, Leash>;

struct End {
    dim: Dimension,
    pos: [f64; 3],
    w: f64,
    h: f64,
    yaw: f32,
}

impl End {
    fn mid(&self) -> [f64; 3] {
        [self.pos[0], self.pos[1] + self.h / 2.0, self.pos[2]]
    }
}

fn end(g: &TenantInner, id: i32) -> Option<End> {
    if let Some(p) = g.players.get(&id).filter(|p| !p.vitals.is_dead) {
        let (w, h, _) = super::player_move::dims(p);
        return Some(End { dim: p.dimension, pos: [p.x, p.y, p.z], w, h, yaw: p.yaw });
    }
    if let Some(m) = g.mobs.iter().find(|m| m.entity_id == id && m.health > 0.0) {
        let (w, h, _) = crate::mob::dims(m);
        return Some(End { dim: m.dimension, pos: [m.x, m.y, m.z], w, h, yaw: m.yaw });
    }
    let size = |kind: u16| {
        let t = &super::entity_data::VANILLA_ENTITY_TYPES[kind as usize];
        (t.width as f64, t.height as f64)
    };
    if let Some(v) = g.vehicles.iter().find(|v| v.entity_id == id) {
        let (w, h) = size(v.entity_type_id);
        return Some(End { dim: v.dimension, pos: [v.x, v.y, v.z], w, h, yaw: v.yaw });
    }
    let e = g.generic_entities.iter().find(|e| e.entity_id == id)?;
    let (w, h) = size(e.entity_type_id);
    Some(End { dim: e.dimension, pos: [e.x, e.y, e.z], w, h, yaw: 0.0 })
}

fn dist(a: [f64; 3], b: [f64; 3]) -> f64 {
    (0..3).map(|k| (a[k] - b[k]).powi(2)).sum::<f64>().sqrt()
}

/// `Leashable.canBeLeashed`
fn leashable(g: &TenantInner, id: i32) -> bool {
    if g.vehicles.iter().any(|v| v.entity_id == id) {
        return g.vehicles.iter().any(|v| v.entity_id == id && v.kind == VehicleKind::Boat);
    }
    g.mobs.iter().any(|m| {
        m.entity_id == id
            && match m.def().name {
                // Neither enemies nor who has a mind of its own
                "villager" | "wandering_trader" | "bat" | "armor_stand" | "turtle" | "cod" | "salmon" | "pufferfish" | "tropical_fish" | "tadpole" => false,
                "wolf" => m.anger_ticks == 0,
                "bee" | "polar_bear" => true,
                _ => !m.is_hostile() || matches!(m.def().name, "skeleton_horse" | "zombie_horse"),
            }
    })
}

/// `leashSnapDistance` and `leashElasticDistance`
fn lengths(g: &TenantInner, id: i32) -> (f64, f64) {
    match g.mobs.iter().find(|m| m.entity_id == id).map(|m| m.def().name) {
        Some("happy_ghast") => (16.0, 10.0),
        _ => (12.0, 6.0),
    }
}

impl TenantInner {
    pub fn holder_of(&self, id: i32) -> Option<i32> {
        match self.leashes.get(&id)?.holder {
            Holder::Entity(h) => Some(h),
            _ => None,
        }
    }

    /// Everything on a lead of `holder`.
    pub fn led_by(&self, holder: i32) -> Vec<i32> {
        let mut l: Vec<i32> = self.leashes.iter().filter(|(_, l)| l.holder == Holder::Entity(holder)).map(|(k, _)| *k).collect();
        l.sort_unstable();
        l
    }

    /// `LeashData.CODEC`
    pub fn leash_tag(&self, id: i32) -> Option<Tag> {
        let by = |u: Uuid| {
            let mut c = Compound::new();
            c.put("UUID", uuid_tag(u));
            Tag::Compound(c)
        };
        let at = |p: BlockPos| Tag::IntArray(vec![p.x, p.y, p.z]);
        Some(match self.leashes.get(&id)?.holder {
            Holder::Saved(u) => by(u),
            Holder::SavedKnot(p) => at(p),
            Holder::Entity(h) => match self.generic_entities.iter().find(|e| e.entity_id == h) {
                Some(e) => at(BlockPos::new(e.x.floor() as i32, e.y.floor() as i32, e.z.floor() as i32)),
                None => by(self.players.get(&h).map(|p| p.uuid).or_else(|| self.entity_view(h).map(|v| v.uuid))?),
            },
        })
    }

    /// A lead from NBT; its holder is looked for later.
    pub fn load_leash(&mut self, id: i32, t: &Tag) {
        let holder = match t {
            Tag::IntArray(p) if p.len() == 3 => Holder::SavedKnot(BlockPos::new(p[0], p[1], p[2])),
            Tag::Compound(c) => match c.get("UUID") {
                Some(Tag::IntArray(a)) if a.len() == 4 => Holder::Saved(Uuid::from_u128(a.iter().fold(0u128, |u, v| u << 32 | *v as u32 as u128))),
                _ => return,
            },
            _ => return,
        };
        self.leashes.insert(id, Leash { holder, spin: 0.0, was: [0.0; 3], holder_was: [0.0; 3], ticks: 0 });
    }
}

impl TenantRuntime {
    /// `ClientboundSetEntityLinkPacket`
    pub(crate) fn link_packet(&self, id: i32, holder: i32) -> bytes::Bytes {
        build_packet(play_cb::SET_ENTITY_LINK, self.compression(), |w| {
            w.write_i32(id);
            w.write_i32(holder);
        })
    }

    /// `canHaveALeashAttachedTo`
    fn reaches_leash(&self, g: &TenantInner, id: i32, to: i32) -> bool {
        let (Some(a), Some(b)) = (end(g, id), end(g, to)) else { return false };
        id != to && a.dim == b.dim && dist(a.mid(), b.mid()) <= lengths(g, id).0 && leashable(g, id)
    }

    /// `setLeashedTo`
    pub(crate) fn leash(&self, g: &mut TenantInner, id: i32, to: i32) {
        let (Some(a), Some(b)) = (end(g, id), end(g, to)) else { return };
        let old = g.holder_of(id);
        g.leashes.insert(id, Leash { holder: Holder::Entity(to), spin: 0.0, was: a.pos, holder_was: b.pos, ticks: 0 });
        g.to_watchers(id, self.link_packet(id, to));
        if let Some(o) = old.filter(|o| *o != to) {
            self.unheld(g, o);
        }
        if g.vehicle_of(id).is_some() {
            self.stop_riding(g, id);
        }
    }

    /// `notifyLeasheeRemoved`: a knot nobody is tied to disappears.
    fn unheld(&self, g: &mut TenantInner, holder: i32) {
        let knot = g.generic_entities.iter().any(|e| e.entity_id == holder && e.kind() == "leash_knot");
        if knot && g.led_by(holder).is_empty() {
            g.generic_entities.retain(|e| e.entity_id != holder);
        }
    }

    /// `dropLeash` / `removeLeash`
    pub(crate) fn unleash(&self, g: &mut TenantInner, id: i32, drops: bool) {
        let Some(l) = g.leashes.remove(&id) else { return };
        if let Some(m) = g.mobs.iter_mut().find(|m| m.entity_id == id) {
            m.home = None;
        }
        let Holder::Entity(holder) = l.holder else { return };
        let (dim, at) = match end(g, id) {
            Some(e) => (e.dim, e.pos),
            None => (end(g, holder).map_or(Dimension::OVERWORLD, |e| e.dim), l.was),
        };
        if drops {
            if let Some(i) = atomic_data::item_id_by_name("lead") {
                self.spawn_dropped_item_locked(g, dim, ItemStack::new(i as i32, 1), at[0], at[1], at[2]);
            }
        }
        g.to_watchers(id, self.link_packet(id, 0));
        self.unheld(g, holder);
    }

    /// The holder is gone: every lead falls.
    pub(crate) fn release_all(&self, g: &mut TenantInner, holder: i32) {
        for id in g.led_by(holder) {
            self.unleash(g, id, true);
        }
    }

    fn sound_of(&self, g: &TenantInner, id: i32, sound: &str) {
        let silent = g.mobs.iter().any(|m| m.entity_id == id && m.ext.as_ref().is_some_and(|x| x.silent));
        if let Some(e) = end(g, id).filter(|_| !silent) {
            // Entity.playSound with the source of its kind
            let source = if g.mobs.iter().any(|m| m.entity_id == id && m.is_hostile()) { 5 } else { 6 };
            g.play_sound(e.dim, (e.pos[0], e.pos[1], e.pos[2]), sound, source, 1.0, 1.0, None, self.compression());
        }
    }

    /// The parts of `Entity.interact` about leads; `None` when it is not about them.
    pub(crate) fn use_with_lead(&self, g: &mut TenantInner, eid: i32, id: i32, hand: u8, sneaking: bool) -> Option<R> {
        let held = self.hand_item(g, eid, hand);
        let n = if held.is_empty() { "air" } else { item_name(held.item_id) };
        let baby = g.mobs.iter().any(|m| m.entity_id == id && m.is_baby);
        if sneaking && !baby && leashable(g, id) {
            // Everything the player leads goes on a lead of this one.
            let mut any = false;
            for l in g.led_by(eid) {
                if l != id && self.reaches_leash(g, l, id) {
                    self.leash(g, l, id);
                    any = true;
                }
            }
            if any {
                self.sound_of(g, id, "item.lead.tied");
                return Some(R::Server);
            }
        }
        if n == "shears" && self.cut_leads(g, id) {
            let at = end(g, id).map(|e| (e.dim, e.pos));
            if let Some((dim, p)) = at {
                let c = (p[0].floor() + 0.5, p[1].floor() + 0.5, p[2].floor() + 0.5);
                g.play_sound(dim, c, "item.shears.snip", 7, 1.0, 1.0, None, self.compression());
            }
            self.hurt_hand(g, eid, hand, 1);
            return Some(R::Success);
        }
        None
    }

    /// `shearOffAllLeashConnections`
    fn cut_leads(&self, g: &mut TenantInner, id: i32) -> bool {
        let mut any = g.holder_of(id).is_some();
        if any {
            self.unleash(g, id, true);
        }
        for l in g.led_by(id) {
            self.unleash(g, l, true);
            any = true;
        }
        any
    }

    /// The end of `Entity.interact`: taking an animal on a lead and off again.
    pub(crate) fn use_lead(&self, g: &mut TenantInner, eid: i32, id: i32, hand: u8) -> R {
        if g.holder_of(id) == Some(eid) {
            let creative = g.players.get(&eid).is_some_and(|p| p.gamemode == 1);
            self.unleash(g, id, !creative);
            self.sound_of(g, id, "item.lead.untied");
            return R::Success;
        }
        let held = self.hand_item(g, eid, hand);
        let by_player = g.holder_of(id).is_some_and(|h| g.players.contains_key(&h));
        let may = g.mobs.iter().any(|m| m.entity_id == id) || g.vehicles.iter().any(|v| v.entity_id == id && v.kind == VehicleKind::Boat);
        if held.is_empty() || item_name(held.item_id) != "lead" || by_player || !may {
            return R::Pass;
        }
        if self.reaches_leash(g, id, eid) {
            if g.holder_of(id).is_some() {
                self.unleash(g, id, true);
            }
            self.leash(g, id, eid);
            self.sound_of(g, id, "item.lead.tied");
            // `shrink`, also in creative; the hand is refilled after the interaction
            self.set_hand_item(g, eid, hand, super::container::shrunk(&held, 1));
        }
        R::Success
    }

    /// `LeashFenceKnotEntity.interact`
    pub(crate) fn use_knot(&self, g: &mut TenantInner, eid: i32, id: i32, sneaking: bool) -> R {
        if let Some(r) = self.use_with_lead(g, eid, id, 0, false) {
            return r;
        }
        let mut any = false;
        for l in g.led_by(eid) {
            if self.reaches_leash(g, l, id) {
                self.leash(g, l, id);
                any = true;
            }
        }
        if !any && !sneaking {
            for l in g.led_by(id) {
                if self.reaches_leash(g, l, eid) {
                    self.leash(g, l, eid);
                    any = true;
                }
            }
        }
        if any {
            self.thing_sound(g, id, "item.lead.tied");
            return R::Success;
        }
        R::Pass
    }

    /// `LeadItem.bindPlayerMobs`: tie everything the player leads to a fence.
    pub(crate) fn tie_to_fence(&self, g: &mut TenantInner, eid: i32, pos: BlockPos) -> bool {
        let Some(dim) = g.players.get(&eid).map(|p| p.dimension) else { return false };
        if !tagged(g.world_for_mut(dim).get_block(pos), "fences") {
            return false;
        }
        let led = g.led_by(eid);
        let Some(_) = led.first() else { return false };
        let knot = self.knot_at(g, dim, pos);
        let mut any = false;
        for l in led {
            self.thing_sound(g, knot, "item.lead.tied");
            if self.reaches_leash(g, l, knot) {
                self.leash(g, l, knot);
                any = true;
            }
        }
        if !any {
            g.generic_entities.retain(|e| e.entity_id != knot);
        }
        any
    }

    /// `LeashFenceKnotEntity.getOrCreateKnot`
    fn knot_at(&self, g: &mut TenantInner, dim: Dimension, p: BlockPos) -> i32 {
        let here = |e: &&crate::mob_ai::GenericEntity| {
            e.dimension == dim && e.kind() == "leash_knot" && (e.x.floor() as i32, e.y.floor() as i32, e.z.floor() as i32) == (p.x, p.y, p.z)
        };
        if let Some(e) = g.generic_entities.iter().find(here) {
            return e.entity_id;
        }
        let mut n = Compound::new();
        n.put("block_pos", Tag::IntArray(vec![p.x, p.y, p.z]));
        self.load_entity(g, "leash_knot", Uuid::new_v4(), dim, [p.x as f64 + 0.5, p.y as f64 + 0.375, p.z as f64 + 0.5], &n).unwrap_or(-1)
    }

    /// `Leashable.tickLeash` of everything on a lead.
    pub(crate) fn tick_leashes(&self, g: &mut TenantInner) {
        if g.leashes.is_empty() {
            return;
        }
        let mut ids: Vec<i32> = g.leashes.keys().copied().collect();
        ids.sort_unstable();
        for id in ids {
            self.tick_leash(g, id);
        }
    }

    fn tick_leash(&self, g: &mut TenantInner, id: i32) {
        let Some(l) = g.leashes.get_mut(&id) else { return };
        l.ticks += 1;
        let ticks = l.ticks;
        match l.holder {
            Holder::Entity(_) => {}
            Holder::Saved(u) => {
                let found = g.players.values().find(|p| p.uuid == u).map(|p| p.entity_id).or_else(|| g.entity_view_by_uuid(u).map(|v| v.eid));
                match found {
                    Some(h) => self.leash(g, id, h),
                    None if ticks > 100 => {
                        g.leashes.remove(&id);
                        if let (Some(e), Some(i)) = (end(g, id), atomic_data::item_id_by_name("lead")) {
                            self.spawn_dropped_item_locked(g, e.dim, ItemStack::new(i as i32, 1), e.pos[0], e.pos[1], e.pos[2]);
                        }
                    }
                    None => {}
                }
            }
            Holder::SavedKnot(p) => {
                if let Some(dim) = end(g, id).map(|e| e.dim) {
                    let k = self.knot_at(g, dim, p);
                    self.leash(g, id, k);
                }
            }
        }
        let Some(holder) = g.holder_of(id) else { return };
        let Some(dim) = end(g, id).map(|e| e.dim) else { return };
        let drops = g.rules(dim).get_bool(super::gamerules::rule::DO_ENTITY_DROPS);
        let (Some(a), Some(b)) = (end(g, id), end(g, holder)) else {
            return self.unleash(g, id, drops);
        };
        if a.dim != b.dim {
            return;
        }
        // Leashable.tickLeash: a ghast knows what hangs on it by four leads.
        if let Some(i) = crate::mob::index_of(g, holder) {
            let quad = super::riding::body(g, id).is_some_and(|b| b.kind.contains("boat") || b.kind.contains("raft") || matches!(b.kind, "horse" | "donkey" | "mule" | "skeleton_horse" | "zombie_horse" | "camel" | "sniffer"));
            if let Some(h) = crate::mob::ghasts::state_mut(&mut g.mobs[i]).filter(|_| quad) {
                h.holds = 5;
            }
        }
        let d = dist(a.mid(), b.mid());
        let (snap, elastic) = lengths(g, id);
        // PathfinderMob.whenLeashedTo
        let at = BlockPos::new(b.pos[0].floor() as i32, b.pos[1].floor() as i32, b.pos[2].floor() as i32);
        if let Some(m) = g.mobs.iter_mut().find(|m| m.entity_id == id) {
            m.home = Some((at, elastic as i32 - 1));
        }
        if d > snap {
            g.play_sound(b.dim, (b.pos[0], b.pos[1], b.pos[2]), "item.lead.break", 6, 1.0, 1.0, None, self.compression());
            self.unleash(g, id, true);
            if let Some(a) = g.mobs.iter_mut().find(|m| m.entity_id == id).and_then(|m| m.ai.as_mut()) {
                a.disabled |= crate::mob::goals::MOVE;
            }
            return;
        }
        let Some(l) = g.leashes.get(&id) else { return };
        let (was, holder_was, mut spin) = (l.was, l.holder_was, l.spin);
        let calm = |g: &TenantInner, i: i32| g.mobs.iter().any(|m| m.entity_id == i && m.no_ai());
        let moved = |from: [f64; 3], to: [f64; 3], still: bool| if still { [0.0; 3] } else { [0, 1, 2].map(|k| to[k] - from[k]) };
        let own = moved(was, a.pos, calm(g, id));
        let theirs = moved(holder_was, b.pos, calm(g, holder));
        let mut pulled = false;
        if d > elastic - b.w - a.w {
            // computeElasticInteraction with one point on each
            let turn = |v: [f64; 3], yaw: f32| {
                let r = -(yaw as f64).to_radians();
                [v[0] * r.cos() + v[2] * r.sin(), v[1], v[2] * r.cos() - v[0] * r.sin()]
            };
            let arm = turn([0.0, 0.5 * a.h, 0.5 * a.w], a.yaw);
            let from = [0, 1, 2].map(|k| a.pos[k] + arm[k]);
            let to = [b.pos[0], b.pos[1] + 0.5 * b.h, b.pos[2]];
            let len = dist(from, to);
            if len >= elastic {
                pulled = true;
                let mut f = [0, 1, 2].map(|k| (to[k] - from[k]) / len * (len - elastic));
                let torque = arm[2] * f[0] - arm[0] * f[2];
                if own.iter().zip(&f).map(|(x, y)| x * y).sum::<f64>() >= 0.0 {
                    f = f.map(|v| v * 0.3f32 as f64);
                }
                spin += 10.0 * torque;
                let add = [0, 1, 2].map(|k| f[k] * [0.8, 0.2, 0.8][k] + (theirs[k] - own[k]) * 0.11);
                if let Some(m) = g.mobs.iter_mut().find(|m| m.entity_id == id) {
                    (m.vx, m.vy, m.vz) = (m.vx + add[0], m.vy + add[1], m.vz + add[2]);
                } else if let Some(v) = g.vehicles.iter_mut().find(|v| v.entity_id == id) {
                    (v.vx, v.vy, v.vz) = (v.vx + add[0], v.vy + add[1], v.vz + add[2]);
                }
            }
        }
        let ground = g.mobs.iter().find(|m| m.entity_id == id).and_then(|m| m.ai.as_ref()).is_some_and(|a| a.on_ground);
        if let Some(m) = g.mobs.iter_mut().find(|m| m.entity_id == id) {
            m.yaw = (m.yaw as f64 - spin) as f32;
            if !pulled && !m.no_ai() {
                // closeRangeLeashBehaviour: it walks after whoever holds it.
                let speed = if m.def().name.contains("llama") { 2.0 } else { 1.0 };
                if let Some(ai) = m.ai.as_mut() {
                    ai.disabled &= !crate::mob::goals::MOVE;
                    let far = dist(a.pos, b.pos);
                    let k = if far > 1.0e-4 { (far - 2.0).max(0.0) / far } else { 0.0 };
                    ai.follow = Some(([0, 1, 2].map(|i| a.pos[i] + (b.pos[i] - a.pos[i]) * k), speed));
                }
            }
        } else if let Some(v) = g.vehicles.iter_mut().find(|v| v.entity_id == id) {
            v.yaw = (v.yaw as f64 - spin) as f32;
        }
        // angularFriction
        let rub = if ground {
            let w = g.world_for_mut(a.dim);
            atomic_data::block_def_for_state(w.get_block(BlockPos::new(a.pos[0].floor() as i32, (a.pos[1] - 0.500_001).floor() as i32, a.pos[2].floor() as i32)))
                .slipperiness
                * 0.91
        } else {
            0.91
        };
        if let Some(l) = g.leashes.get_mut(&id) {
            (l.was, l.holder_was, l.spin) = (a.pos, b.pos, spin * rub as f64);
        }
    }
}

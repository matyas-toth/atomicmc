//! NPCs and holograms as the packets that put them in front of a client.
//!
//! None of them is an entity of the game. Their packets are made once, when somebody changes them, and every client gets
//! the same bytes. Only a text that is different for everybody is written for everybody.

use super::Sort;
use super::config::{Action, Common, Content, Entry, Hologram, Line, Npc, POSES, SITTING, Style};
use super::skins::{self, VIEWER};
use super::words::{self, Nature, See, Values, Words};
use crate::looks::Facts;
use crate::mob::meta::{angle, encode_equipment};
use crate::mob::wrap_degrees;
use crate::mob_ai::WorldMob;
use crate::tenant::TenantRuntime;
use crate::vanilla::attributes::{AttrHolder, AttrOverride, attr, encode_attributes};
use crate::vanilla::cmd_items::parse_item_arg;
use crate::vanilla::entity_data::VANILLA_ENTITY_TYPES;
use crate::vanilla::entity_state::{is_mob, load_mob};
use crate::vanilla::nbt::{Compound, Tag, parse_snbt_compound};
use crate::vanilla::server_state::Team;
use crate::vanilla::things::{hang_data, thing_data};
use crate::worlds::config::Spot;
use atomic_protocol::ids::play_cb;
use atomic_protocol::items::ItemStack;
use atomic_protocol::packets::{
    encode_remove_entities, encode_rotate_head, encode_set_passengers, encode_spawn_entity,
    encode_spawn_entity_with_data, encode_spawn_player, write_slot,
};
use atomic_protocol::types::{PacketWriter, build_packet};
use atomic_world::{Dimension, World};
use bytes::Bytes;
use std::hash::{Hash, Hasher};
use std::sync::Arc;
use uuid::Uuid;

const BYTE: u8 = 0;
const INT: u8 = 1;
const FLOAT: u8 = 3;
const COMPONENT: u8 = 5;
const ITEM: u8 = 7;
const BOOL: u8 = 8;
const POSE: u8 = 21;
const VECTOR3: u8 = 33;
const QUATERNION: u8 = 34;

/// Ticks between two pictures of something that moves.
const FRAME: u32 = 2;
/// How far the head can turn before the body comes along.
const NECK: f32 = 60.0;
/// Between the head and the name above it, for each block the body is wide: from below, a large head would hide the name.
const GAP: f64 = 0.25 / 0.6;
/// Clients let items float so much above where they are, on average.
const FLOATING: f64 = 0.11;
/// Of a line of text without any scale.
const TEXT: f64 = 0.25;

/// An NPC or a hologram, ready to be shown.
pub struct Thing {
    pub key: u32,
    pub sort: Sort,
    pub world: World,
    pub name: String,
    pub dim: Dimension,
    pub at: [f64; 3],
    pub common: Common,
    /// How far around `at` it can be clicked.
    pub size: f64,
    pub body: Option<Body>,
    /// An NPC has one page, which is its name.
    pub pages: Vec<Panel>,
    /// Entity ids of the players who see it.
    pub seen_by: Vec<i32>,
    /// Its number, if a plugin shows it.
    pub own: Option<u64>,
    /// Every entity of it.
    marks: Vec<Mark>,
    /// Ticks in which displays glide to a new place.
    glide: u8,
    /// It was moved, so the packets have to be made again for whoever comes next.
    pub stale: bool,
    /// Its texts can be different although nothing in them changes by itself.
    pub fresh: bool,
    /// What moves the parts of a rig.
    pub moves: Option<super::rig::Moves>,
}

/// An entity and where it is.
#[derive(Clone, Copy)]
struct Mark {
    id: i32,
    at: [f64; 3],
    /// Yaw and pitch, and whether they are those of the whole thing.
    rot: (f32, f32),
    turns: (bool, bool),
    /// Clients let it glide as long as they are told.
    display: bool,
    /// It is where its seat is.
    rides: bool,
}

/// Hands out entity ids: first those something had before, so that clients keep its entities.
pub struct Ids<'a> {
    rt: &'a TenantRuntime,
    old: std::vec::IntoIter<i32>,
    uuid: Option<Uuid>,
    marks: Vec<Mark>,
    glide: u8,
    values: &'a Values,
}

impl<'a> Ids<'a> {
    pub fn new(rt: &'a TenantRuntime, old: Option<&Thing>, values: &'a Values) -> Self {
        let ids: Vec<i32> = old.iter().flat_map(|t| &t.marks).map(|m| m.id).collect();
        let uuid = old.and_then(|t| t.body.as_ref()).map(|b| b.uuid);
        Self { rt, old: ids.into_iter(), uuid, marks: Vec::new(), glide: old.map_or(0, |t| t.glide), values }
    }

    fn next(&mut self, at: [f64; 3], rot: (f32, f32), turns: (bool, bool), display: bool) -> i32 {
        let id = self.old.next().unwrap_or_else(|| self.rt.alloc_entity_id());
        self.marks.push(Mark { id, at, rot, turns, display, rides: false });
        id
    }

    pub fn runtime(&self) -> &'a TenantRuntime {
        self.rt
    }

    pub fn glide(&self) -> u8 {
        self.glide
    }

    /// The last one sits on something.
    fn rides(&mut self) {
        if let Some(m) = self.marks.last_mut() {
            m.rides = true;
        }
    }
}

/// The same for the same entity id.
fn uuid_of(id: i32) -> Uuid {
    Uuid::from_u64_pair(0x6174_6F6D_6963_4000, 0x8000_0000_0000_0000 | u64::from(id as u32))
}

pub enum Info {
    /// It is not a player.
    None,
    Same(Bytes),
    /// The skin of whoever looks.
    Viewer,
}

pub struct Body {
    pub id: i32,
    pub uuid: Uuid,
    pub info: Info,
    /// The color it glows in, and its name in the team that has it.
    pub team: Option<(u8, String)>,
    packets: Vec<Bytes>,
    ids: Vec<i32>,
    /// Whether it has a head to turn.
    alive: bool,
    eyes: f64,
    /// How far it looks, and whether everybody sees something else.
    pub look: Option<(f64, bool)>,
    rest: (f32, f32),
    /// How it stands for everybody.
    pub now: Turn,
}

/// Angles of body, head and pitch as clients get them.
pub type Turn = [i8; 3];

/// Lines above each other.
#[derive(Default)]
pub struct Panel {
    pub(super) still: Vec<Bytes>,
    pub texts: Vec<Part>,
    pub(super) ids: Vec<i32>,
    /// Mobs in it, which would push players away.
    members: Vec<String>,
    /// What clicks go to.
    pub click: Option<i32>,
    pub actions: Vec<Action>,
    /// Of all its lines together.
    height: f64,
}

/// Lines in one entity.
pub struct Part {
    id: i32,
    born: Bytes,
    /// Everything about it but the text.
    look: Vec<u8>,
    lines: Vec<Words>,
    nature: Nature,
    /// Ticks after which its text can be different.
    pub every: u32,
    /// What everybody sees, unless it is personal.
    shared: Option<Shared>,
}

struct Shared {
    tick: u64,
    hash: u64,
    nbt: Vec<u8>,
    whole: Option<Bytes>,
    change: Option<Bytes>,
}

/// Where a panel is.
struct Base<'a> {
    at: [f64; 3],
    yaw: f32,
    pitch: f32,
    style: &'a Style,
    from_bottom: bool,
    every: u32,
    range: f64,
    /// Whether its yaw and pitch are those of the whole thing.
    turns: bool,
    glide: u8,
    clickable: bool,
}

fn entry(out: &mut PacketWriter, i: u8, kind: u8, f: impl FnOnce(&mut PacketWriter)) {
    out.write_u8(i);
    out.write_varint(i32::from(kind));
    f(out);
}

pub(super) fn data(id: i32, comp: Option<usize>, f: impl FnOnce(&mut PacketWriter)) -> Bytes {
    build_packet(play_cb::SET_ENTITY_DATA, comp, |w| {
        w.write_varint(id);
        f(w);
        w.write_u8(0xFF);
    })
}

fn type_id(name: &str) -> u16 {
    atomic_data::entity_id_by_name(name).unwrap_or_default()
}

fn team(color: u8, method: u8, who: &str, comp: Option<usize>) -> Bytes {
    // Names of clients cannot be told to stay away, but teams can: nobody is pushed, and no name of Minecraft is above it.
    let t = Team { color, nametag: 1, collision: 1, ..Team::new(&format!("atomicmc.{color}")) };
    t.packet(method, &[who.to_string()], comp)
}

/// Put somebody into the team of a color. `made` are the teams the client has.
pub fn join_team(color: u8, who: &str, made: &mut u32, comp: Option<usize>) -> Bytes {
    let bit = 1 << color;
    let method = if *made & bit == 0 { 0 } else { 3 };
    *made |= bit;
    team(color, method, who, comp)
}

/// The team without a color.
pub const PLAIN: u8 = 21;

/// `PlayerInfoUpdate` with only `ADD_PLAYER`, so that the name is not in the list on Tab.
pub fn info_packet(uuid: Uuid, name: &str, properties: &[(&str, &str, Option<&str>)], comp: Option<usize>) -> Bytes {
    build_packet(play_cb::PLAYER_INFO_UPDATE, comp, |w| {
        w.write_u8(1);
        w.write_varint(1);
        w.write_uuid(uuid);
        w.write_str(name);
        w.write_varint(properties.len() as i32);
        for (name, value, signature) in properties {
            w.write_str(name);
            w.write_str(value);
            w.write_bool(signature.is_some());
            if let Some(s) = signature {
                w.write_str(s);
            }
        }
    })
}

/// The name of the profile, which nobody gets to see.
pub fn profile_name(uuid: Uuid) -> String {
    format!("npc_{:08x}", uuid.as_u128() as u32)
}

/// An entity that is only in packets.
struct Made {
    packets: Vec<Bytes>,
    width: f64,
    height: f64,
    eyes: f64,
    alive: bool,
    member: String,
}

#[derive(Default)]
struct Extras {
    scale: f64,
    /// Glowing, invisible and so on, as clients get them.
    flags: u8,
    pose: u8,
    equipment: Vec<(u8, ItemStack)>,
}

fn make(
    rt: &TenantRuntime,
    id: i32,
    uuid: Uuid,
    kind: &str,
    nbt: &Compound,
    at: [f64; 3],
    (yaw, pitch): (f32, f32),
    x: &Extras,
) -> Made {
    let comp = rt.compression();
    let etype = type_id(kind);
    let d = &VANILLA_ENTITY_TYPES[usize::from(etype)];
    let [px, py, pz] = at;
    let mut out;
    let (mut width, mut height, mut eyes, alive);
    if kind == "player" {
        width = 0.6;
        (height, eyes) = match x.pose {
            5 => (1.5, 1.27),
            1 | 3 => (0.6, 0.4),
            2 => (0.2, 0.2),
            _ => (1.8, 1.62),
        };
        alive = true;
        out = vec![encode_spawn_player(id, uuid, px, py, pz, yaw, pitch, comp)];
        // Every layer of the skin
        out.push(data(id, comp, |w| entry(w, 17, BYTE, |w| w.write_u8(0x7F))));
    } else if atomic_data::entity_def(etype).is_some_and(is_mob) {
        let mut m = WorldMob::new(id, uuid, etype, Dimension::OVERWORLD, px, py, pz);
        let mut nbt = nbt.clone();
        nbt.put("Silent", Tag::Byte(1));
        load_mob(&mut m, &nbt);
        (m.x, m.y, m.z, m.yaw) = (px, py, pz, yaw);
        (width, height, eyes) = crate::mob::dims(&m);
        alive = true;
        out = rt.mob_spawn_packets(&m);
    } else {
        (width, height, eyes, alive) = (f64::from(d.width), f64::from(d.height), f64::from(d.eye_height), false);
        let extra = match kind {
            "falling_block" => {
                let state = nbt
                    .get("BlockState")
                    .and_then(Tag::as_compound)
                    .and_then(crate::vanilla::entity_nbt::block_state_from_nbt);
                i32::from(state.or_else(|| atomic_data::default_state_by_name("sand")).unwrap_or_default())
            }
            _ => hang_data(kind, Some(nbt)),
        };
        out = vec![encode_spawn_entity_with_data(
            id,
            uuid,
            i32::from(etype),
            at.into(),
            yaw,
            pitch,
            extra,
            (0.0, 0.0, 0.0),
            comp,
        )];
        let mut l = thing_data(kind, Some(nbt));
        if kind == "item" {
            let item = nbt.get("Item").and_then(Tag::as_compound).and_then(crate::vanilla::cmd_data::item_from_nbt);
            let mut w = PacketWriter::new();
            w.write_varint(i32::from(ITEM));
            write_slot(&mut w, item.unwrap_or_else(|| ItemStack::new(1, 1)));
            l.push((8, w.into_bytes()));
        }
        // It would fall on the client otherwise.
        l.retain(|e| e.0 != 5);
        l.push((5, vec![BOOL, 1]));
        out.push(data(id, comp, |w| {
            for (i, v) in &l {
                w.write_u8(*i);
                w.write_bytes(v);
            }
        }));
    }
    if x.flags != 0 || x.pose != 0 {
        out.push(data(id, comp, |w| {
            entry(w, 0, BYTE, |w| w.write_u8(x.flags));
            entry(w, 6, POSE, |w| w.write_varint(i32::from(x.pose)));
        }));
    }
    if alive && x.scale != 1.0 {
        (width, height, eyes) = (width * x.scale, height * x.scale, eyes * x.scale);
        let holder = if kind == "player" { AttrHolder::Player } else { AttrHolder::Mob(etype) };
        let scale = AttrOverride { attr: attr::SCALE, base: Some(x.scale), modifiers: Vec::new() };
        out.push(encode_attributes(id, holder, &[scale], comp));
    }
    if !x.equipment.is_empty() {
        out.push(encode_equipment(id, &x.equipment, comp));
    }
    let member = if kind == "player" { profile_name(uuid) } else { uuid.to_string() };
    Made { packets: out, width, height, eyes, alive, member }
}

impl Body {
    /// Give it a new direction. `None` when clients would see no difference.
    pub fn turn(&self, eyes_at: [f64; 3], to: Option<[f64; 3]>) -> Turn {
        let (rest, pitch) = self.rest;
        let Some(to) = to else { return [angle(rest), angle(rest), angle(pitch)] };
        let d = [0, 1, 2].map(|i| to[i] - eyes_at[i]);
        let flat = d[0].hypot(d[2]);
        let (yaw, pitch) = if flat < 1.0e-3 {
            (rest, if d[1] > 0.0 { -90.0 } else { 90.0 })
        } else {
            (crate::mob::yaw_to(d[0], d[2]), -d[1].atan2(flat).to_degrees() as f32)
        };
        if !self.alive {
            return [angle(yaw), angle(yaw), angle(pitch)];
        }
        let off = wrap_degrees(yaw - rest);
        let body = if off.abs() > NECK { yaw - NECK.copysign(off) } else { rest };
        [angle(body), angle(yaw), angle(pitch)]
    }

    pub fn turn_packets(&self, t: Turn, comp: Option<usize>) -> Vec<Bytes> {
        let mut out = vec![build_packet(play_cb::MOVE_ENTITY_ROT, comp, |w| {
            w.write_varint(self.id);
            w.write_i8(t[0]);
            w.write_i8(t[2]);
            w.write_bool(true);
        })];
        if self.alive {
            out.push(encode_rotate_head(self.id, f32::from(t[1]) * 360.0 / 256.0 + 0.1, comp));
        }
        out
    }
}

impl Part {
    fn text(&self, see: &See) -> Vec<u8> {
        let mut all = Vec::new();
        for (i, line) in self.lines.iter().enumerate() {
            if i > 0 {
                all.push(atomic_plugin_api::Text::new("\n"));
            }
            let mut filled = line.fill(see);
            if filled.is_empty() && self.lines.len() == 1 {
                filled.push(atomic_plugin_api::Text::new(" "));
            }
            all.append(&mut filled);
        }
        let mut w = PacketWriter::new();
        words::write(&mut w, &all);
        w.into_bytes()
    }

    fn packet(&self, nbt: &[u8], whole: bool, comp: Option<usize>) -> Bytes {
        data(self.id, comp, |w| {
            if whole {
                w.write_bytes(&self.look);
            }
            entry(w, 23, COMPONENT, |w| w.write_bytes(nbt));
        })
    }

    /// The packet with the text as it is now, and what tells it from another one. `None` when the client has it already.
    pub(crate) fn now(&mut self, see: &See, whole: bool, known: u64, comp: Option<usize>) -> (Option<Bytes>, u64) {
        let hash = |b: &[u8]| {
            let mut h = rustc_hash::FxHasher::default();
            b.hash(&mut h);
            h.finish()
        };
        if self.nature.personal {
            let nbt = self.text(see);
            let h = hash(&nbt);
            return ((whole || h != known).then(|| self.packet(&nbt, whole, comp)), h);
        }
        if self.shared.as_ref().is_none_or(|s| s.tick != see.tick && !self.nature.is_still()) {
            let nbt = self.text(see);
            let h = hash(&nbt);
            match &mut self.shared {
                Some(s) if s.hash == h => s.tick = see.tick,
                s => *s = Some(Shared { tick: see.tick, hash: h, nbt, whole: None, change: None }),
            }
        }
        let Some(mut s) = self.shared.take() else { return (None, known) };
        let h = s.hash;
        let out = (whole || h != known).then(|| {
            let kept = if whole { &mut s.whole } else { &mut s.change };
            kept.get_or_insert_with(|| self.packet(&s.nbt, whole, comp)).clone()
        });
        self.shared = Some(s);
        (out, h)
    }

    pub fn is_quiet(&self) -> bool {
        self.nature.is_quiet()
    }
}

impl Panel {
    /// Everything of it, for somebody who does not see it yet. Gives back what tells its texts apart.
    fn show(
        &mut self,
        facts: &Facts,
        (tick, page, pages): (u64, usize, usize),
        values: &Values,
        made: &mut u32,
        comp: Option<usize>,
        send: &mut dyn FnMut(Bytes),
    ) -> Vec<u64> {
        for who in &self.members {
            send(join_team(PLAIN, who, made, comp));
        }
        self.still.iter().for_each(|b| send(b.clone()));
        let see = See { values, facts, tick, page, pages };
        let one = |t: &mut Part| {
            send(t.born.clone());
            let (packet, hash) = t.now(&see, true, 0, comp);
            packet.into_iter().for_each(&mut *send);
            hash
        };
        self.texts.iter_mut().map(one).collect()
    }
}

impl Thing {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn of_rig(
        ids: Ids, key: u32, world: World, dim: Dimension, at: [f64; 3], common: Common, size: f64, panel: Panel, moves: Option<super::rig::Moves>,
    ) -> Self {
        Self {
            key,
            sort: Sort::Hologram,
            world,
            name: String::new(),
            dim,
            at,
            common,
            size,
            body: None,
            pages: vec![panel],
            seen_by: Vec::new(),
            own: None,
            glide: ids.glide,
            marks: ids.marks,
            stale: false,
            fresh: false,
            moves,
        }
    }

    pub fn ids(&self, page: usize) -> Arc<[i32]> {
        let body = self.body.iter().flat_map(|b| &b.ids);
        body.chain(self.pages.get(page).into_iter().flat_map(|p| &p.ids)).copied().collect()
    }

    /// Entities that can be clicked.
    pub fn clickable(&self) -> impl Iterator<Item = i32> + '_ {
        self.body.iter().map(|b| b.id).chain(self.pages.iter().filter_map(|p| p.click))
    }

    pub fn eyes_at(&self) -> [f64; 3] {
        [self.at[0], self.at[1] + self.body.as_ref().map_or(0.0, |b| b.eyes), self.at[2]]
    }

    pub(crate) fn show_body(
        &self,
        facts: &Facts,
        turn: Turn,
        made: &mut u32,
        comp: Option<usize>,
        send: &mut dyn FnMut(Bytes),
    ) {
        let Some(b) = &self.body else { return };
        match &b.info {
            Info::None => {}
            Info::Same(info) => send(info.clone()),
            Info::Viewer => {
                let own: Vec<_> = facts
                    .p
                    .properties
                    .iter()
                    .filter(|p| p.0 == "textures")
                    .map(|(n, v, s)| (n.as_str(), v.as_str(), s.as_deref()))
                    .collect();
                send(info_packet(b.uuid, &profile_name(b.uuid), &own, comp));
            }
        }
        if let Some((color, who)) = &b.team {
            send(join_team(*color, who, made, comp));
        }
        b.packets.iter().for_each(|p| send(p.clone()));
        b.turn_packets(turn, comp).into_iter().for_each(send);
    }

    pub(crate) fn show_page(
        &mut self,
        facts: &Facts,
        (tick, page): (u64, usize),
        values: &Values,
        made: &mut u32,
        comp: Option<usize>,
        send: &mut dyn FnMut(Bytes),
    ) -> Vec<u64> {
        let pages = self.pages.len();
        let shown = self.pages.get_mut(page).map(|p| p.show(facts, (tick, page, pages), values, made, comp, send));
        shown.unwrap_or_default()
    }

    /// Whether clients cannot tell it from another one, apart from what its texts say.
    pub fn looks_like(&self, o: &Self) -> bool {
        let info = |b: &Body| match &b.info {
            Info::None => None,
            Info::Same(p) => Some(p.clone()),
            Info::Viewer => Some(Bytes::new()),
        };
        let bodies = match (&self.body, &o.body) {
            (None, None) => true,
            (Some(a), Some(b)) => {
                (a.id, a.uuid, &a.team, &a.packets, info(a)) == (b.id, b.uuid, &b.team, &b.packets, info(b))
            }
            _ => false,
        };
        let part = |(a, b): (&Part, &Part)| (a.id, &a.born, &a.look) == (b.id, &b.born, &b.look);
        let page = |(a, b): (&Panel, &Panel)| {
            (&a.still, &a.ids, &a.members, a.click) == (&b.still, &b.ids, &b.members, b.click)
                && a.texts.len() == b.texts.len()
                && a.texts.iter().zip(&b.texts).all(part)
        };
        (self.dim, self.at) == (o.dim, o.at)
            && bodies
            && self.pages.len() == o.pages.len()
            && self.pages.iter().zip(&o.pages).all(page)
    }

    /// Put all of it somewhere else in its dimension, and say how clients hear of that. Each packet has its entity.
    pub fn move_to(&mut self, to: Spot, glide: u8, comp: Option<usize>) -> Vec<(i32, Bytes)> {
        let new = [to.x, to.y, to.z];
        let by = [0, 1, 2].map(|i| new[i] - self.at[i]);
        let mut out = Vec::new();
        let main = self.body.as_mut().map(|b| {
            b.rest = (to.yaw, to.pitch);
            if b.look.is_none() {
                b.now = b.turn([0.0; 3], None);
            }
            (b.id, b.now, b.alive)
        });
        for m in &mut self.marks {
            let was = m.at;
            m.at = [0, 1, 2].map(|i| was[i] + by[i]);
            if m.turns.0 {
                m.rot.0 = to.yaw;
            }
            if m.turns.1 {
                m.rot.1 = to.pitch;
            }
            if m.display && self.glide != glide {
                out.push((m.id, data(m.id, comp, |w| entry(w, 10, INT, |w| w.write_varint(i32::from(glide))))));
            }
            if m.rides {
                continue;
            }
            let body = main.filter(|b| b.0 == m.id).map(|b| b.1);
            let rot = body.map_or((angle(m.rot.0), angle(m.rot.1)), |t| (t[0], t[2]));
            // The same steps as clients count in, so that nothing drifts.
            let steps = |v: f64| (v * 4096.0).round() as i64;
            let d = [0, 1, 2].map(|i| steps(m.at[i]) - steps(was[i]));
            let near = d.iter().all(|d| (-32768..=32767).contains(d));
            let kind = if near { play_cb::MOVE_ENTITY_POS_ROT } else { play_cb::ENTITY_POSITION_SYNC };
            out.push((
                m.id,
                build_packet(kind, comp, |w| {
                    w.write_varint(m.id);
                    if near {
                        d.iter().for_each(|d| w.write_i16(*d as i16));
                        w.write_i8(rot.0);
                        w.write_i8(rot.1);
                    } else {
                        m.at.iter().chain(&[0.0; 3]).for_each(|v| w.write_f64(*v));
                        w.write_f32(f32::from(rot.0) * 360.0 / 256.0);
                        w.write_f32(f32::from(rot.1) * 360.0 / 256.0);
                    }
                    w.write_bool(true);
                }),
            ));
        }
        if let Some((id, now, true)) = main {
            out.push((id, encode_rotate_head(id, f32::from(now[1]) * 360.0 / 256.0 + 0.1, comp)));
        }
        (self.at, self.glide, self.stale) = (new, glide, true);
        out
    }

    /// Take over packets that were made again for the same entities.
    pub fn renew(&mut self, mut new: Self) {
        new.seen_by = std::mem::take(&mut self.seen_by);
        new.fresh = self.fresh;
        if let (Some(new), Some(was)) = (&mut new.body, &self.body) {
            new.now = was.now;
        }
        *self = new;
    }

    /// For somebody who sees it for the first time while it glides: from where it is now, `back` from its goal, it takes
    /// the ticks that are left.
    pub fn midway(&self, page: usize, back: [f64; 3], left: u8, comp: Option<usize>) -> Vec<Bytes> {
        let ids = self.ids(page);
        let mut out = Vec::new();
        for m in self.marks.iter().filter(|m| m.display && !m.rides && ids.contains(&m.id)) {
            let place = |back: [f64; 3]| {
                build_packet(play_cb::ENTITY_POSITION_SYNC, comp, |w| {
                    w.write_varint(m.id);
                    (0..3).for_each(|i| w.write_f64(m.at[i] + back[i]));
                    (0..3).for_each(|_| w.write_f64(0.0));
                    w.write_f32(m.rot.0);
                    w.write_f32(m.rot.1);
                    w.write_bool(true);
                })
            };
            let within = |ticks: u8| data(m.id, comp, |w| entry(w, 10, INT, |w| w.write_varint(i32::from(ticks))));
            out.extend([within(0), place(back), within(left), place([0.0; 3])]);
        }
        out
    }

    /// An entity of a page, and where clients have it.
    pub fn anchor(&self, page: usize) -> Option<(i32, [f64; 3])> {
        let ids = self.ids(page);
        self.marks.iter().find(|m| !m.rides && ids.contains(&m.id)).map(|m| (m.id, m.at))
    }

    /// The entity somebody clicks to click this.
    pub fn target(&self, page: usize) -> i32 {
        let main = self.body.as_ref().filter(|b| b.alive).map(|b| b.id);
        let panel = self.pages.get(page).and_then(|p| p.click);
        main.or(panel).or_else(|| self.marks.first().map(|m| m.id)).unwrap_or_default()
    }

    /// The entities that have the text of a page, from top to bottom.
    pub fn texts(&self, page: usize) -> Vec<i32> {
        self.pages.get(page).into_iter().flat_map(|p| &p.texts).map(|t| t.id).collect()
    }

    /// Whether there is something to do for it while somebody looks.
    pub fn is_busy(&self) -> bool {
        self.moves.is_some()
            || self.body.as_ref().is_some_and(|b| b.look.is_some())
            || self.pages.iter().any(|p| p.texts.iter().any(|t| !t.is_quiet()))
    }
}

pub fn hide(ids: &[i32], comp: Option<usize>) -> Option<Bytes> {
    (!ids.is_empty()).then(|| encode_remove_entities(ids, comp))
}

pub(super) fn display(ids: &mut Ids, kind: &str, at: [f64; 3], (yaw, pitch): (f32, f32), turns: (bool, bool)) -> (i32, Bytes) {
    let id = ids.next(at, (yaw, pitch), turns, kind.ends_with("_display"));
    let [x, y, z] = at;
    let comp = ids.rt.compression();
    (id, encode_spawn_entity(id, uuid_of(id), i32::from(type_id(kind)), x, y, z, yaw, pitch, comp))
}

/// Something without a look that others sit on.
fn seat(ids: &mut Ids, at: [f64; 3], yaw: f32, turns: bool) -> (i32, Vec<Bytes>) {
    let (id, born) = display(ids, "item_display", at, (yaw, 0.0), (turns, false));
    let glides = |w: &mut PacketWriter| entry(w, 10, INT, |w| w.write_varint(i32::from(ids.glide)));
    let more = (ids.glide > 0).then(|| data(id, ids.rt.compression(), glides));
    (id, std::iter::once(born).chain(more).collect())
}

/// What displays have in common.
fn display_look(w: &mut PacketWriter, up: f64, scale: f64, billboard: usize, brightness: Option<u8>, b: &Base) {
    if b.glide > 0 {
        entry(w, 10, INT, |w| w.write_varint(i32::from(b.glide)));
    }
    let mut vector = |i: u8, v: [f64; 3]| entry(w, i, VECTOR3, |w| v.iter().for_each(|v| w.write_f32(*v as f32)));
    vector(11, [0.0, up, 0.0]);
    vector(12, [scale; 3]);
    entry(w, 15, BYTE, |w| w.write_u8(billboard as u8));
    if let Some(b) = brightness {
        entry(w, 16, INT, |w| w.write_varint(i32::from(b) << 4 | i32::from(b) << 20));
    }
    // Clients stop at 64 blocks by themselves.
    entry(w, 17, FLOAT, |w| w.write_f32((b.range / 64.0 + 0.2).max(1.0) as f32));
}

fn text_look(b: &Base, up: f64) -> Vec<u8> {
    let s = b.style;
    let mut w = PacketWriter::new();
    display_look(&mut w, up, s.scale, s.billboard, s.brightness, b);
    entry(&mut w, 24, INT, |w| w.write_varint(if s.line_width == 0 { 1_000_000 } else { s.line_width as i32 }));
    entry(&mut w, 25, INT, |w| w.write_varint(s.background as i32));
    entry(&mut w, 26, BYTE, |w| w.write_u8((u32::from(s.opacity) * 255 / 100) as u8));
    entry(&mut w, 27, BYTE, |w| {
        w.write_u8(u8::from(s.shadow) | u8::from(s.see_through) << 1 | [0, 8, 16][s.alignment])
    });
    w.into_bytes()
}

/// Whether an item looks like a whole block.
fn is_cube(item: &ItemStack) -> bool {
    let name = atomic_protocol::items::item_name(item.item_id);
    atomic_data::default_state_by_name(name.trim_start_matches("minecraft:"))
        .is_some_and(atomic_data::state_props::full_block)
}

/// The entity clicks go to where there is nothing else to click.
pub(super) fn click_box(ids: &mut Ids, at: [f64; 3], width: f64, height: f64) -> (i32, [Bytes; 2]) {
    let (id, born) = display(ids, "interaction", at, (0.0, 0.0), (false, false));
    let look = data(id, ids.rt.compression(), |w| {
        entry(w, 8, FLOAT, |w| w.write_f32(width as f32));
        entry(w, 9, FLOAT, |w| w.write_f32(height as f32));
        // The arm swings.
        entry(w, 10, BOOL, |w| w.write_bool(true));
    });
    (id, [born, look])
}

fn panel(ids: &mut Ids, lines: &[Line], actions: &[Action], b: &Base) -> Panel {
    let rt = ids.rt;
    let comp = rt.compression();
    let s = b.style;
    let natural = TEXT * s.scale;
    let mut made: Vec<(&Line, Content)> = lines.iter().filter_map(|l| Some((l, l.content().ok()?))).collect();
    for (_, content) in &mut made {
        if let Content::Text(words) = content {
            words.take_values(ids.values);
        }
    }
    // Entities are made before anybody knows where they go, because their height counts.
    let mut out = Panel { actions: actions.to_vec(), ..Panel::default() };
    let heights: Vec<f64> = made
        .iter()
        .map(|(l, c)| {
            l.height.unwrap_or_else(|| match c {
                Content::Text(_) => natural,
                Content::Icon(_) => 0.6,
                Content::Head(_, size) => 0.7 * size * s.scale,
                Content::Entity(kind, nbt) => {
                    let x = Extras { scale: s.scale, ..Extras::default() };
                    make(rt, 0, Uuid::nil(), kind, nbt, [0.0; 3], (0.0, 0.0), &x).height + 0.1
                }
            })
        })
        .collect();
    let total: f64 = heights.iter().sum();
    let mut top = if b.from_bottom { total } else { 0.0 };
    let bottom = top - total;
    out.height = total;
    // Lines that are where they would be anyway go into one entity.
    let mut open: Option<(Vec<Words>, Nature, f64)> = None;
    let mut width: f64 = 0.5;
    let close = |open: &mut Option<(Vec<Words>, Nature, f64)>, ids: &mut Ids, out: &mut Panel| {
        if let Some((lines, nature, up)) = open.take() {
            text(ids, out, b, b.at, lines, nature, up);
        }
    };
    for ((line, content), height) in made.into_iter().zip(heights) {
        top -= height;
        let at = [b.at[0] + line.x, b.at[1], b.at[2] + line.z];
        let there = [at[0], at[1] + top, at[2]];
        match content {
            Content::Text(words) => {
                width = width.max(words.plain().chars().count() as f64 * 0.15 * s.scale);
                let nature = words.nature();
                let aside = line.x != 0.0 || line.z != 0.0 || (height - natural).abs() > 1.0e-6;
                if aside {
                    close(&mut open, ids, &mut out);
                    text(ids, &mut out, b, at, vec![words], nature, top);
                    continue;
                }
                match &mut open {
                    // What changes is sent alone, unless they share a background.
                    Some((lines, n, up)) if s.background != 0 || nature.is_still() && n.is_still() => {
                        lines.push(words);
                        (*n, *up) = (n.and(nature), top);
                    }
                    _ => {
                        close(&mut open, ids, &mut out);
                        open = Some((vec![words], nature, top));
                    }
                }
                continue;
            }
            Content::Icon(item) => {
                let there = [at[0], at[1] + top - if is_cube(&item) { 0.0 } else { FLOATING }, at[2]];
                // It sits on something without a look, so that neither water nor gravity takes it along.
                let (seat, born) = seat(ids, there, 0.0, false);
                let (id, icon) = display(ids, "item", there, (0.0, 0.0), (false, false));
                ids.rides();
                out.still.extend(born);
                out.still.push(icon);
                out.still.push(data(id, comp, |w| {
                    entry(w, 5, BOOL, |w| w.write_bool(true));
                    entry(w, 8, ITEM, |w| write_slot(w, item));
                }));
                out.still.push(encode_set_passengers(seat, &[id], comp));
                out.ids.extend([id, seat]);
            }
            Content::Head(item, size) => {
                let block = atomic_protocol::items::item_name(item.item_id);
                let skull = block.ends_with("_head") || block.ends_with("_skull");
                let side = 0.6 * size * s.scale;
                // A head fills the lower half of its block, everything else all of it.
                let (scale, up) = if skull { (side * 2.0, side / 2.0) } else { (side, 0.0) };
                let middle = [at[0], at[1] + top + height / 2.0, at[2]];
                let (id, born) = display(ids, "item_display", middle, (b.yaw, 0.0), (b.turns, false));
                out.still.push(born);
                out.still.push(data(id, comp, |w| {
                    // Upright, but towards whoever looks if the text does that.
                    display_look(w, up, scale, usize::from(s.billboard != 0), s.brightness, b);
                    if !is_cube(&item) {
                        // Only the fronts of whole blocks are where the front of a text is.
                        entry(w, 13, QUATERNION, |w| [0.0, 1.0, 0.0, 0.0].iter().for_each(|v| w.write_f32(*v)));
                    }
                    entry(w, 23, ITEM, |w| write_slot(w, item));
                }));
                out.ids.push(id);
            }
            Content::Entity(kind, nbt) => {
                let id = ids.next(there, (b.yaw, 0.0), (b.turns, false), false);
                let x = Extras { scale: s.scale, ..Extras::default() };
                let e = make(rt, id, uuid_of(id), &kind, &nbt, there, (b.yaw, 0.0), &x);
                out.still.extend(e.packets);
                out.ids.push(id);
                if e.alive {
                    out.members.push(e.member);
                }
            }
        }
        close(&mut open, ids, &mut out);
    }
    close(&mut open, ids, &mut out);
    if !actions.is_empty() || b.clickable {
        let (id, packets) = click_box(ids, [b.at[0], b.at[1] + bottom, b.at[2]], width.min(2.0), total.max(0.25));
        out.still.extend(packets);
        out.ids.push(id);
        out.click = Some(id);
    }
    out
}

/// Another entity with text. Its place is where the whole panel turns, and `up` where its lowest line is.
fn text(ids: &mut Ids, out: &mut Panel, b: &Base, at: [f64; 3], lines: Vec<Words>, nature: Nature, up: f64) {
    if lines.iter().all(|l| *l == Words::default()) {
        return;
    }
    let (id, born) = display(ids, "text_display", at, (b.yaw, b.pitch), (b.turns, b.turns));
    let every = if nature.moving { FRAME } else { b.every };
    out.ids.push(id);
    out.texts.push(Part { id, born, look: text_look(b, up), lines, nature, every, shared: None });
}

/// The NPC as it is shown, and whether its skin still has to be found.
pub fn npc(mut ids_of: Ids, n: &Npc, key: u32, world: World, name: &str) -> (Thing, bool) {
    let rt = ids_of.rt;
    let comp = rt.compression();
    let at = [n.at.x, n.at.y, n.at.z];
    let id = ids_of.next(at, (n.at.yaw, n.at.pitch), (true, true), false);
    let uuid = ids_of.uuid.unwrap_or_else(Uuid::new_v4);
    let mut nbt = n.data.as_deref().and_then(|d| parse_snbt_compound(d).ok()).unwrap_or_default();
    if n.baby {
        nbt.put("IsBaby", Tag::Byte(1));
        nbt.put("Age", Tag::Int(-24000));
    }
    let equipment =
        n.equipment.iter().filter_map(|(slot, item)| Some((*slot as u8, parse_item_arg(item).ok()?))).collect();
    let flags = u8::from(n.pose == 1) << 1 | u8::from(n.invisible) << 5 | u8::from(n.glowing.is_some()) << 6;
    let x = Extras { scale: n.scale, flags, pose: POSES[n.pose].1, equipment };
    let made = make(rt, id, uuid, &n.kind, &nbt, at, (n.at.yaw, n.at.pitch), &x);
    let mut packets = made.packets;
    let mut ids = vec![id];
    let (mut height, mut eyes) = (made.height, made.eyes);
    if n.pose == SITTING && made.alive {
        ids_of.rides();
        let (seat, born) = seat(&mut ids_of, at, n.at.yaw, true);
        packets.extend(born);
        packets.push(encode_set_passengers(seat, &[id], comp));
        ids.push(seat);
        (height, eyes) = (height - 0.6 * n.scale, eyes - 0.6 * n.scale);
    }
    let mut missing = false;
    let info = match (n.kind.as_str(), n.skin.as_deref()) {
        ("player", Some(VIEWER)) => Info::Viewer,
        ("player", source) => {
            let root = rt.home.as_ref().map(|h| h.layout.root.clone()).unwrap_or_default();
            let skin = source.and_then(|s| skins::known(&root, s, n.slim));
            missing = source.is_some() && skin.is_none();
            let own: Vec<_> = skin.iter().map(|s| ("textures", s.value.as_str(), Some(s.signature.as_str()))).collect();
            Info::Same(info_packet(uuid, &profile_name(uuid), &own, comp))
        }
        _ => Info::None,
    };
    let style = Style::default();
    let base = Base {
        at: [at[0], at[1] + height + (made.width * GAP).clamp(0.25, 1.0) + n.name_height, at[2]],
        yaw: 0.0,
        pitch: 0.0,
        style: &style,
        from_bottom: true,
        every: 20,
        range: n.common.view_distance,
        turns: false,
        glide: ids_of.glide,
        clickable: false,
    };
    let lines: Vec<Line> = n.name.iter().map(|l| Line { text: l.clone(), ..Line::default() }).collect();
    let mut above = panel(&mut ids_of, &lines, &[], &base);
    above.actions = n.actions.clone();
    if !made.alive && (n.common.clickable || !n.actions.is_empty()) {
        let (click, packets) = click_box(&mut ids_of, at, 1.0, height.max(0.5));
        above.still.extend(packets);
        above.ids.push(click);
        above.click = Some(click);
    }
    let rest = (n.at.yaw, n.at.pitch);
    let team = made.alive.then(|| (n.glowing.unwrap_or(PLAIN), made.member));
    let look = n.look.map(|r| (r, n.look_at == 1));
    let mut body = Body { id, uuid, info, team, packets, ids, alive: made.alive, eyes, look, rest, now: [0; 3] };
    body.now = body.turn([0.0; 3], None);
    let (dim, size) = (world.dimension(n.dim), height + 1.0);
    let thing = Thing {
        key,
        sort: Sort::Npc,
        world,
        name: name.into(),
        dim,
        at,
        common: n.common.clone(),
        size,
        body: Some(body),
        pages: vec![above],
        seen_by: Vec::new(),
        own: None,
        glide: ids_of.glide,
        marks: ids_of.marks,
        stale: false,
        fresh: false,
        moves: None,
    };
    (thing, missing)
}

pub fn hologram(mut ids: Ids, h: &Hologram, key: u32, world: World, name: &str) -> Thing {
    let at = [h.at.x, h.at.y, h.at.z];
    let base = Base {
        at,
        yaw: h.at.yaw,
        pitch: h.at.pitch,
        style: &h.style,
        from_bottom: h.from_bottom,
        every: h.update_interval,
        range: h.common().view_distance,
        turns: true,
        glide: ids.glide,
        clickable: h.common.clickable,
    };
    let pages: Vec<Panel> = h.pages.iter().map(|p| panel(&mut ids, &p.lines, &p.actions, &base)).collect();
    let tallest = pages.iter().map(|p| p.height).fold(0.0, f64::max);
    let (dim, size) = (world.dimension(h.dim), 2.0 + tallest);
    Thing {
        key,
        sort: Sort::Hologram,
        world,
        name: name.into(),
        dim,
        at,
        common: h.common.clone(),
        size,
        body: None,
        pages,
        seen_by: Vec::new(),
        own: None,
        glide: ids.glide,
        marks: ids.marks,
        stale: false,
        fresh: false,
        moves: None,
    }
}

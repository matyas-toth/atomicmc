//! Filled maps (`MapItem`, `MapItemSavedData`): drawn by whoever holds them, with everybody who
//! carries one, frames, banners and the places explorer maps lead to.

use super::nbt::{parse_snbt, Compound, Tag};
use crate::tenant::{TenantInner, TenantRuntime};
use atomic_protocol::ids::play_cb;
use atomic_protocol::items::{item_name, ItemStack};
use atomic_protocol::text::Text;
use atomic_protocol::types::{build_packet, BlockPos};
use atomic_world::vredstone::{face_sturdy, tagged, Dir};
use atomic_world::worldgen::level::HeightmapKind;
use atomic_world::{blocks, ChunkPos, Dimension};
use bytes::Bytes;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::sync::Arc;

/// `MapDecorationTypes` in the order of their registry.
pub const MARKS: [&str; 35] = [
    "player", "frame", "red_marker", "blue_marker", "target_x", "target_point", "player_off_map", "player_off_limits", "mansion", "monument",
    "banner_white", "banner_orange", "banner_magenta", "banner_light_blue", "banner_yellow", "banner_lime", "banner_pink", "banner_gray",
    "banner_light_gray", "banner_cyan", "banner_purple", "banner_blue", "banner_brown", "banner_green", "banner_red", "banner_black", "red_x",
    "village_desert", "village_plains", "village_savanna", "village_snowy", "village_taiga", "jungle_temple", "swamp_hut", "trial_chambers",
];
const COLORS: [&str; 16] = [
    "white", "orange", "magenta", "light_blue", "yellow", "lime", "pink", "gray", "light_gray", "cyan", "purple", "blue", "brown", "green", "red", "black",
];

pub fn mark_id(name: &str) -> u8 {
    let n = name.trim_start_matches("minecraft:");
    // Trades call them by what is there.
    let village = n.strip_suffix("_village").map(|v| format!("village_{v}"));
    let n = village.as_deref().unwrap_or(match n {
        "ocean_monument" => "monument",
        "woodland_mansion" => "mansion",
        n => n,
    });
    MARKS.iter().position(|m| *m == n).unwrap_or(0) as u8
}

/// `explorationMapElement`
fn explores(kind: u8) -> bool {
    matches!(MARKS[kind as usize % MARKS.len()], "mansion" | "monument" | "jungle_temple" | "swamp_hut" | "trial_chambers")
        || MARKS[kind as usize % MARKS.len()].starts_with("village_")
}

/// `trackCount`
fn counts(kind: u8) -> bool {
    MARKS[kind as usize % MARKS.len()].starts_with("banner_")
}

/// Colour of the map item for what it leads to, if it has one of its own.
fn item_color(kind: u8) -> Option<i32> {
    Some(match MARKS[kind as usize % MARKS.len()] {
        "mansion" => 5_393_476,
        "monument" => 3_830_373,
        "trial_chambers" => 12_741_452,
        n if n.starts_with("village_") || matches!(n, "jungle_temple" | "swamp_hut") => 10_066_329,
        _ => return None,
    })
}

#[derive(Debug, Clone, PartialEq)]
struct Mark {
    kind: u8,
    x: i8,
    z: i8,
    rot: u8,
    name: Option<Text>,
}

/// `HoldingPlayer`
#[derive(Debug, Clone)]
struct Holder {
    eid: i32,
    /// Corner and opposite corner of what changed.
    dirty: Option<[u8; 4]>,
    marks: bool,
    tick: i32,
    step: i32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Banner {
    pos: (i32, i32, i32),
    color: u8,
    /// Its name as SNBT.
    name: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Map {
    pub id: i32,
    dim: u8,
    x: i32,
    z: i32,
    pub scale: u8,
    tracking: bool,
    unlimited: bool,
    pub locked: bool,
    #[serde(with = "runs")]
    colors: Arc<[u8; 16384]>,
    #[serde(default)]
    banners: Vec<Banner>,
    /// Position, turn and entity of frames it hangs in.
    #[serde(default)]
    frames: Vec<((i32, i32, i32), i32, i32)>,
    /// What is shown on it, in the order it was added.
    #[serde(skip)]
    marks: Vec<(String, Mark)>,
    #[serde(skip)]
    holders: Vec<Holder>,
    /// Banners and frames read from disk are not shown yet.
    #[serde(skip, default = "yes")]
    unread: bool,
}

fn yes() -> bool {
    true
}

/// Colours as runs of `count, colour`, in hexadecimal.
mod runs {
    use super::*;

    pub fn serialize<S: Serializer>(c: &Arc<[u8; 16384]>, s: S) -> Result<S::Ok, S::Error> {
        let mut out = String::new();
        let mut i = 0;
        while i < c.len() {
            let n = c[i..].iter().take(255).take_while(|v| **v == c[i]).count();
            out.push_str(&format!("{n:02x}{:02x}", c[i]));
            i += n;
        }
        s.serialize_str(&out)
    }

    pub fn deserialize<'d, D: Deserializer<'d>>(d: D) -> Result<Arc<[u8; 16384]>, D::Error> {
        let s = String::deserialize(d)?;
        let mut out = [0u8; 16384];
        let mut i = 0;
        for run in s.as_bytes().chunks_exact(4) {
            let v = std::str::from_utf8(run).ok().and_then(|r| u16::from_str_radix(r, 16).ok()).unwrap_or(0x0100);
            let n = ((v >> 8) as usize).min(out.len() - i);
            out[i..i + n].fill(v as u8);
            i += n;
        }
        Ok(Arc::new(out))
    }
}

/// `clampMapCoordinate`
fn clamp(v: f32) -> i8 {
    if v <= -63.0 {
        -128
    } else if v >= 63.0 {
        127
    } else {
        (v as f64 * 2.0 + 0.5) as i32 as i8
    }
}

fn inside(x: f32, z: f32) -> bool {
    (-63.0..=63.0).contains(&x) && (-63.0..=63.0).contains(&z)
}

impl Map {
    /// `createFresh`
    fn fresh(id: i32, dim: Dimension, x: i32, z: i32, scale: u8, tracking: bool, unlimited: bool) -> Self {
        let i = 128 * (1 << scale);
        let mid = |v: i32| ((v as f64 + 64.0) / i as f64).floor() as i32 * i + i / 2 - 64;
        Map {
            id,
            dim: dim as u8,
            x: mid(x),
            z: mid(z),
            scale,
            tracking,
            unlimited,
            locked: false,
            colors: Arc::new([0; 16384]),
            banners: Vec::new(),
            frames: Vec::new(),
            marks: Vec::new(),
            holders: Vec::new(),
            unread: false,
        }
    }

    fn holder(&mut self, eid: i32) -> &mut Holder {
        let i = self.holders.iter().position(|h| h.eid == eid).unwrap_or_else(|| {
            self.holders.push(Holder { eid, dirty: Some([0, 0, 127, 127]), marks: true, tick: 0, step: 0 });
            self.holders.len() - 1
        });
        &mut self.holders[i]
    }

    fn set_color(&mut self, x: usize, z: usize, c: u8) -> bool {
        if self.colors[x + z * 128] == c {
            return false;
        }
        Arc::make_mut(&mut self.colors)[x + z * 128] = c;
        let (x, z) = (x as u8, z as u8);
        for h in &mut self.holders {
            h.dirty = Some(h.dirty.map_or([x, z, x, z], |d| [d[0].min(x), d[1].min(z), d[2].max(x), d[3].max(z)]));
        }
        true
    }

    fn remove_mark(&mut self, key: &str) {
        let n = self.marks.len();
        self.marks.retain(|m| m.0 != key);
        if self.marks.len() != n {
            self.holders.iter_mut().for_each(|h| h.marks = true);
        }
    }

    /// `calculateRotation`
    fn turn(&self, day_time: Option<i64>, yaw: f64) -> u8 {
        if let Some(t) = day_time.filter(|_| self.dim == Dimension::TheNether as u8) {
            let i = (t / 10) as i32;
            return (i.wrapping_mul(i).wrapping_mul(34_187_121).wrapping_add(i.wrapping_mul(121)) >> 15 & 15) as u8;
        }
        let d = if yaw < 0.0 { yaw - 8.0 } else { yaw + 8.0 };
        (d * 16.0 / 360.0) as i32 as u8 & 15
    }

    /// `addDecoration`
    fn add_mark(&mut self, kind: u8, day_time: Option<i64>, key: &str, x: f64, z: f64, yaw: f64, name: Option<Text>) {
        let i = (1 << self.scale) as f32;
        let (fx, fz) = ((x - self.x as f64) as f32 / i, (z - self.z as f64) as f32 / i);
        let what = if kind == 0 {
            if inside(fx, fz) {
                Some((0, self.turn(day_time, yaw)))
            } else if fx.abs() < 320.0 && fz.abs() < 320.0 {
                Some((6, 0))
            } else {
                self.unlimited.then_some((7, 0))
            }
        } else {
            (inside(fx, fz) || self.unlimited).then(|| (kind, self.turn(day_time, yaw)))
        };
        let Some((kind, rot)) = what else { return self.remove_mark(key) };
        let new = Mark { kind, x: clamp(fx), z: clamp(fz), rot, name };
        match self.marks.iter_mut().find(|m| m.0 == key) {
            Some(m) if m.1 == new => return,
            Some(m) => m.1 = new,
            None => self.marks.push((key.to_string(), new)),
        }
        self.holders.iter_mut().for_each(|h| h.marks = true);
    }

    /// What was on it when it was saved.
    fn read(&mut self) {
        if !std::mem::take(&mut self.unread) {
            return;
        }
        for b in self.banners.clone() {
            self.show_banner(&b);
        }
        for (p, rot, eid) in self.frames.clone() {
            self.add_mark(1, None, &format!("frame-{eid}"), p.0 as f64, p.2 as f64, rot as f64, None);
        }
    }

    fn show_banner(&mut self, b: &Banner) {
        let name = b.name.as_deref().and_then(|n| parse_snbt(n).ok()).map(|t| super::server_state::component(&t));
        self.add_mark(10 + b.color, None, &banner_key(b.pos), b.pos.0 as f64 + 0.5, b.pos.2 as f64 + 0.5, 180.0, name);
    }

    /// `HoldingPlayer.nextUpdatePacket`
    fn news(&mut self, eid: i32, comp: Option<usize>) -> Option<Bytes> {
        let i = self.holders.iter().position(|h| h.eid == eid)?;
        let h = &mut self.holders[i];
        if h.dirty.is_none() && h.tick % 5 != 0 {
            h.tick += 1;
            return None;
        }
        let patch = h.dirty.take();
        let mut marks = false;
        if h.marks {
            marks = h.tick % 5 == 0;
            h.tick += 1;
            h.marks &= !marks;
        }
        if patch.is_none() && !marks {
            return None;
        }
        Some(build_packet(play_cb::MAP_ITEM_DATA, comp, |w| {
            w.write_varint(self.id);
            w.write_u8(self.scale);
            w.write_bool(self.locked);
            w.write_bool(marks);
            if marks {
                w.write_varint(self.marks.len() as i32);
                for (_, m) in &self.marks {
                    w.write_varint(m.kind as i32);
                    w.write_u8(m.x as u8);
                    w.write_u8(m.z as u8);
                    w.write_u8(m.rot);
                    w.write_bool(m.name.is_some());
                    if let Some(n) = &m.name {
                        n.write_nbt(w);
                    }
                }
            }
            match patch {
                Some([x, z, x1, z1]) => {
                    let (width, height) = (x1 - x + 1, z1 - z + 1);
                    w.write_u8(width);
                    w.write_u8(height);
                    w.write_u8(x);
                    w.write_u8(z);
                    w.write_varint(width as i32 * height as i32);
                    for r in z..=z1 {
                        let row = r as usize * 128;
                        w.write_bytes(&self.colors[row + x as usize..=row + x1 as usize]);
                    }
                }
                None => w.write_u8(0),
            }
        }))
    }
}

fn banner_key(p: (i32, i32, i32)) -> String {
    format!("banner-{},{},{}", p.0, p.1, p.2)
}

/// `DataComponents.MAP_ID`
pub fn map_id(s: &ItemStack) -> Option<i32> {
    (!s.is_empty() && item_name(s.item_id) == "filled_map").then(|| s.component("map_id")?.trim().parse().ok()).flatten()
}

/// `MapBanner.fromWorld`
fn banner_at(g: &TenantInner, dim: Dimension, p: BlockPos) -> Option<Banner> {
    let st = g.world_for(dim)?.get_block(p);
    if !tagged(st, "banners") {
        return None;
    }
    let n = atomic_data::block_def_for_state(st).name;
    let color = COLORS.iter().position(|c| n.trim_end_matches("_wall_banner").trim_end_matches("_banner") == *c)? as u8;
    let name = g.block_entity_extra.get(&(dim, p)).and_then(|e| e.get("CustomName")).map(super::nbt::to_snbt);
    Some(Banner { pos: (p.x, p.y, p.z), color, name })
}

/// Map colour and depth of the water of a column, and the height it was seen at.
fn column(w: &atomic_world::overlay::TenantWorld, x: i32, z: i32) -> (u8, i32, i32) {
    let min = w.dimension.min_y();
    let mut y = w.height(HeightmapKind::WorldSurface, x, z);
    if y <= min {
        return (11, 0, y);
    }
    let mut st;
    loop {
        y -= 1;
        st = w.get_block(BlockPos::new(x, y, z));
        if atomic_data::state_props::map_color(st) != 0 || y <= min {
            break;
        }
    }
    let wet = |st: u16| atomic_data::state_bits::fluid_kind(st) != 0;
    let mut deep = 0;
    if y > min && wet(st) {
        let mut d = y - 1;
        loop {
            let below = w.get_block(BlockPos::new(x, d, z));
            d -= 1;
            deep += 1;
            if d <= min || !wet(below) {
                break;
            }
        }
        // getCorrectStateForFluidBlock
        if !face_sturdy(st, Dir::Up) {
            st = if atomic_data::state_bits::fluid_kind(st) == 2 { blocks_of("lava") } else { blocks_of("water") };
        }
    }
    (atomic_data::state_props::map_color(st), deep, y)
}

fn blocks_of(n: &str) -> u16 {
    atomic_data::default_state_by_name(n).unwrap_or(blocks::AIR)
}

impl TenantInner {
    pub fn map(&self, id: i32) -> Option<&Map> {
        self.state.maps.iter().find(|m| m.id == id)
    }

    fn new_map(&mut self, m: Map) -> i32 {
        let id = m.id;
        self.state.maps.push(m);
        self.state.map_ids = self.state.map_ids.max(id + 1);
        self.survival_dirty = true;
        id
    }

    /// Scale and whether it is locked or leads somewhere (`isExplorationMap`).
    pub fn facts_of(&self, m: &Map) -> (u8, bool, bool) {
        (m.scale, m.locked, m.marks.iter().any(|k| explores(k.1.kind)))
    }
}

fn filled(id: i32) -> ItemStack {
    let mut s = ItemStack::new(atomic_data::item_id_by_name("filled_map").unwrap_or(0) as i32, 1);
    s.set_component("map_id", &id.to_string());
    s
}

impl TenantRuntime {
    /// `MapItem.create`
    pub(crate) fn create_map(&self, g: &mut TenantInner, dim: Dimension, x: i32, z: i32, scale: u8, unlimited: bool) -> ItemStack {
        let id = g.state.map_ids;
        g.new_map(Map::fresh(id, dim, x, z, scale, true, unlimited));
        filled(id)
    }

    /// `ExplorationMapFunction` and `TreasureMapForEmeralds`: a map to the nearest of some structures.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn explorer_map(&self, g: &mut TenantInner, dim: Dimension, at: BlockPos, to: &str, mark: &str, zoom: u8, radius: i32) -> Option<ItemStack> {
        g.world_for_mut(dim);
        let wanted = atomic_world::worldgen::data::tag_entries("worldgen/structure", Box::leak(to.to_string().into_boxed_str()));
        let w = g.world_for(dim)?;
        let (p, _) = w.source.generator().and_then(|s| s.structures.locate(s, &wanted, at.x, at.z, radius))?;
        let mut s = self.create_map(g, dim, p.x, p.z, zoom, true);
        self.draw_biomes(g, map_id(&s)?);
        let kind = mark_id(mark);
        s.set_component("map_decorations", &format!("{{\"+\":{{type:\"minecraft:{}\",x:{}d,z:{}d,rotation:180.0f}}}}", MARKS[kind as usize], p.x, p.z));
        if let Some(c) = item_color(kind) {
            s.set_component("map_color", &c.to_string());
        }
        Some(s)
    }

    /// `renderBiomePreviewMap`: where the water is, in orange and brown.
    fn draw_biomes(&self, g: &mut TenantInner, id: i32) {
        let Some(k) = g.state.maps.iter().position(|m| m.id == id) else { return };
        let (dim, x, z, i) = (Dimension::from_u8(g.state.maps[k].dim), g.state.maps[k].x, g.state.maps[k].z, 1 << g.state.maps[k].scale);
        let watery = atomic_world::worldgen::data::tag_entries("worldgen/biome", "water_on_map_outlines");
        let Some(s) = g.world_for(dim).map(|w| w.source.clone()) else { return };
        let Some(made) = s.generator() else { return };
        let (x0, z0) = (x / i - 64, z / i - 64);
        let wet: Vec<bool> = (0..128 * 128)
            .map(|n| {
                let b = made.noise.biome_at_quart(((x0 + n % 128) * i) >> 2, 0, ((z0 + n / 128) * i) >> 2);
                watery.contains(&atomic_world::worldgen::biome::biome_name(b))
            })
            .collect();
        let m = &mut g.state.maps[k];
        for a in 1..127i32 {
            for b in 1..127i32 {
                let at = |x: i32, z: i32| wet[(z * 128 + x) as usize];
                let n = (-1..=1).flat_map(|d| (-1..=1).map(move |e| (d, e))).filter(|(d, e)| (*d != 0 || *e != 0) && at(a + d, b + e)).count();
                let (mut color, mut shade) = (0u8, 3u8);
                if at(a, b) {
                    color = 15;
                    if n > 7 && b % 2 == 0 {
                        shade = match (a + (crate::mob::sin(b as f32) * 7.0) as i32) / 8 % 5 {
                            0 | 4 => 0,
                            1 | 3 => 1,
                            2 => 2,
                            _ => 3,
                        };
                    } else if n > 7 {
                        color = 0;
                    } else if n > 5 {
                        shade = 1;
                    } else if n > 1 {
                        shade = 0;
                    }
                } else if n > 0 {
                    color = 26;
                    shade = if n > 3 { 1 } else { 3 };
                }
                if color != 0 {
                    // Rows first, as the game has it
                    m.set_color(a as usize, b as usize, color << 2 | shade);
                }
            }
        }
    }

    /// `EmptyMapItem.use`
    pub(crate) fn use_empty_map(&self, g: &mut TenantInner, eid: i32, hand: u8) {
        let Some((dim, x, z)) = g.players.get(&eid).map(|p| (p.dimension, p.x.floor() as i32, p.z.floor() as i32)) else { return };
        let s = self.hand_item(g, eid, hand);
        self.consume_hand(g, eid, hand);
        self.award_used(g, eid, &s);
        let at = g.players.get(&eid).map_or((0.0, 0.0, 0.0), |p| (p.x, p.y, p.z));
        g.play_sound(dim, at, "ui.cartography_table.take_result", 7, 1.0, 1.0, None, self.compression());
        let new = self.create_map(g, dim, x, z, 0, false);
        if self.hand_item(g, eid, hand).is_empty() {
            self.set_hand_item(g, eid, hand, new);
        } else {
            self.give_or_drop(g, eid, new);
        }
    }

    /// `MapItem.useOn` with a banner: marks it or takes the mark away. False when it is out of reach.
    pub(crate) fn mark_banner(&self, g: &mut TenantInner, s: &ItemStack, dim: Dimension, pos: BlockPos) -> bool {
        let Some(id) = map_id(s) else { return true };
        let b = banner_at(g, dim, pos);
        let Some(m) = g.state.maps.iter_mut().find(|m| m.id == id) else { return true };
        m.read();
        let i = (1 << m.scale) as f64;
        let near = |v: i32, mid: i32| ((v as f64 + 0.5 - mid as f64) / i).abs() <= 63.0;
        let Some(b) = b.filter(|_| near(pos.x, m.x) && near(pos.z, m.z)) else { return false };
        if let Some(k) = m.banners.iter().position(|x| *x == b) {
            m.banners.remove(k);
            m.remove_mark(&banner_key(b.pos));
        } else if m.marks.iter().filter(|k| counts(k.1.kind)).count() < 128 {
            m.banners.retain(|x| x.pos != b.pos);
            m.show_banner(&b);
            m.banners.push(b);
        } else {
            return false;
        }
        g.survival_dirty = true;
        true
    }

    /// `MapItem.inventoryTick` and `synchronizeSpecialItemUpdates` of everybody, and maps in frames.
    pub(crate) fn tick_maps(&self, g: &mut TenantInner) {
        if g.state.maps.is_empty() {
            return;
        }
        let ids: Vec<i32> = g.players.keys().copied().collect();
        for eid in ids {
            self.post_process(g, eid);
            let Some(p) = g.players.get(&eid) else { continue };
            let held = 36 + (p.held_slot as usize % 9);
            let order = (36..45).chain(9..36).chain([8, 7, 6, 5, 45]);
            let maps: Vec<(i32, bool, ItemStack)> =
                order.filter_map(|k| map_id(&p.inventory.slots[k]).map(|id| (id, k == held || k == 45, p.inventory.slots[k]))).collect();
            if maps.is_empty() {
                continue;
            }
            for (id, in_hand, s) in &maps {
                self.carried(g, *id, eid, s, None);
                if *in_hand && g.map(*id).is_some_and(|m| !m.locked) {
                    self.draw(g, *id, eid);
                }
            }
            for (id, ..) in &maps {
                self.send_map(g, *id, eid);
            }
        }
        if g.state.maps.iter().any(|m| !m.frames.is_empty()) || g.generic_entities.iter().any(|e| e.kind().ends_with("item_frame")) {
            self.maps_in_frames(g);
        }
    }

    fn send_map(&self, g: &mut TenantInner, id: i32, eid: i32) {
        let comp = self.compression();
        let Some(b) = g.state.maps.iter_mut().find(|m| m.id == id).and_then(|m| m.news(eid, comp)) else { return };
        if let Some(p) = g.players.get(&eid) {
            let _ = p.tx.try_send(b);
        }
    }

    /// Frames show their maps to everybody near them every half second.
    fn maps_in_frames(&self, g: &mut TenantInner) {
        let now = g.meta.world_age;
        let mut frames = Vec::new();
        for e in g.generic_entities.iter().filter(|e| e.kind().ends_with("item_frame")) {
            let item = e.nbt.as_ref().and_then(|n| n.get("Item")).and_then(Tag::as_compound).and_then(super::cmd_data::item_from_nbt);
            let Some((id, s)) = item.and_then(|s| Some((map_id(&s)?, s))) else { continue };
            let facing = super::things::hang_data(e.kind(), e.nbt.as_deref());
            let p = BlockPos::new(e.x.floor() as i32, e.y.floor() as i32, e.z.floor() as i32);
            frames.push((id, s, e.entity_id, e.dimension, p, facing));
        }
        // Taken out or gone (`removedFromFrame`)
        for m in g.state.maps.iter_mut().filter(|m| !m.frames.is_empty()) {
            let here: Vec<i32> = frames.iter().filter(|f| f.0 == m.id).map(|f| f.2).collect();
            let gone: Vec<i32> = m.frames.iter().map(|f| f.2).filter(|e| !here.contains(e)).collect();
            m.frames.retain(|f| here.contains(&f.2));
            gone.iter().for_each(|e| m.remove_mark(&format!("frame-{e}")));
        }
        for (id, s, frame, dim, p, facing) in frames {
            if (now + frame as i64) % 10 != 0 {
                continue;
            }
            // get2DDataValue: south 0, west 1, north 2, east 3
            let turn = [-1, -1, 2, 0, 1, 3][facing as usize % 6] * 90;
            let near: Vec<i32> = g.players.values().filter(|o| o.dimension == dim && o.tracks(frame)).map(|o| o.entity_id).collect();
            for eid in near {
                self.carried(g, id, eid, &s, Some((p, turn, frame)));
                self.send_map(g, id, eid);
            }
        }
    }

    /// `tickCarriedBy`
    fn carried(&self, g: &mut TenantInner, id: i32, eid: i32, s: &ItemStack, frame: Option<(BlockPos, i32, i32)>) {
        let Some(k) = g.state.maps.iter().position(|m| m.id == id) else { return };
        let mut m = std::mem::replace(&mut g.state.maps[k], Map::fresh(-1, Dimension::Overworld, 0, 0, 0, false, false));
        m.read();
        let time = Some(g.meta.time_of_day);
        m.holder(eid);
        let has = |g: &TenantInner, e: i32| g.players.get(&e).is_some_and(|p| p.inventory.slots.iter().any(|s| map_id(s) == Some(id)));
        let name = |g: &TenantInner, e: i32| g.players.get(&e).map(|p| p.username.clone());
        if let Some(n) = name(g, eid).filter(|_| !has(g, eid)) {
            m.remove_mark(&n);
        }
        for h in m.holders.iter().map(|h| h.eid).collect::<Vec<_>>() {
            let known = name(g, h);
            if known.is_some() && (has(g, h) || frame.is_some()) {
                let p = &g.players[&h];
                if frame.is_none() && p.dimension as u8 == m.dim && m.tracking {
                    let (n, x, z, yaw) = (p.username.clone(), p.x, p.z, p.yaw as f64);
                    m.add_mark(0, time, &n, x, z, yaw, None);
                }
                // MAP_INVISIBILITY_EQUIPMENT
                if h != eid && p.inventory.armor_slots().iter().any(|a| !a.is_empty() && super::interact::item_tagged(a, "map_invisibility_equipment")) {
                    let n = p.username.clone();
                    m.remove_mark(&n);
                }
            } else {
                m.holders.retain(|x| x.eid != h);
                match known {
                    Some(n) => m.remove_mark(&n),
                    None => {
                        // Whoever left is not known by name any more.
                        let here: Vec<String> = g.players.values().map(|p| p.username.clone()).collect();
                        let gone: Vec<String> = m.marks.iter().filter(|k| matches!(k.1.kind, 0 | 6 | 7) && !here.contains(&k.0)).map(|k| k.0.clone()).collect();
                        gone.iter().for_each(|n| m.remove_mark(n));
                    }
                }
            }
        }
        if let Some((p, turn, frame)) = frame.filter(|_| m.tracking) {
            let at = (p.x, p.y, p.z);
            if let Some(old) = m.frames.iter().find(|f| f.0 == at && f.2 != frame).map(|f| f.2) {
                m.remove_mark(&format!("frame-{old}"));
            }
            if m.marks.len() < 128 {
                m.add_mark(1, time, &format!("frame-{frame}"), p.x as f64, p.z as f64, turn as f64, None);
                m.frames.retain(|f| f.0 != at);
                m.frames.push((at, turn, frame));
            }
        }
        if let Some(Ok(Tag::Compound(c))) = s.component("map_decorations").map(|c| parse_snbt(&c)) {
            for (key, v) in &c.0 {
                let Some(v) = v.as_compound().filter(|_| m.marks.iter().all(|k| k.0 != *key)) else { continue };
                let n = |k: &str| v.get(k).and_then(Tag::as_f64).unwrap_or(0.0);
                let kind = mark_id(v.get("type").and_then(Tag::as_str).unwrap_or(""));
                m.add_mark(kind, time, key, n("x"), n("z"), n("rotation"), None);
            }
        }
        g.state.maps[k] = m;
    }

    /// `MapItem.update`: every 16th column around whoever holds it.
    fn draw(&self, g: &mut TenantInner, id: i32, eid: i32) {
        let Some(k) = g.state.maps.iter().position(|m| m.id == id) else { return };
        let Some((dim, px, pz)) = g.players.get(&eid).map(|p| (p.dimension, p.x, p.z)) else { return };
        if g.state.maps[k].dim != dim as u8 {
            return;
        }
        let i = 1 << g.state.maps[k].scale;
        let (cx, cz) = (g.state.maps[k].x, g.state.maps[k].z);
        let at = |v: f64, c: i32| ((v - c as f64).floor() as i32) / i + 64;
        let (mx, mz) = (at(px, cx), at(pz, cz));
        let nether = dim == Dimension::TheNether;
        let r = 128 / i / if nether { 2 } else { 1 };
        let h = g.state.maps[k].holder(eid);
        h.step += 1;
        let step = h.step;
        let banners = g.state.maps[k].banners.clone();
        let mut new: Vec<(usize, usize, u8)> = Vec::new();
        let mut lost: Vec<Banner> = Vec::new();
        {
            let Some(w) = g.world_for(dim) else { return };
            let map = &g.state.maps[k];
            let mut again = false;
            for x in mx - r + 1..mx + r {
                if x & 15 != step & 15 && !again {
                    continue;
                }
                again = false;
                if !(0..128).contains(&x) {
                    continue;
                }
                let mut above = 0.0;
                for z in (mz - r - 1).max(-1)..(mz + r).min(128) {
                    let far = (x - mx).pow(2) + (z - mz).pow(2);
                    let (bx, bz) = ((cx / i + x - 64) * i, (cz / i + z - 64) * i);
                    if !w.is_ready(ChunkPos::from_block(bx, bz)) {
                        continue;
                    }
                    let (mut deep, mut high) = (0, 0.0);
                    let color = if nether {
                        let v = bx.wrapping_add(bz.wrapping_mul(231_871));
                        let v = v.wrapping_mul(v).wrapping_mul(31_287_121).wrapping_add(v.wrapping_mul(11));
                        high = 100.0;
                        if v >> 20 & 1 == 0 { 10 } else { 11 }
                    } else {
                        // Most common colour, the first one on a tie
                        let mut seen: Vec<(u8, u32)> = Vec::new();
                        for a in 0..i {
                            for b in 0..i {
                                let (c, d, y) = column(w, bx + a, bz + b);
                                deep += d;
                                high += y as f64 / (i * i) as f64;
                                match seen.iter_mut().find(|s| s.0 == c) {
                                    Some(s) => s.1 += 1,
                                    None => seen.push((c, 1)),
                                }
                                for f in banners.iter().filter(|f| f.pos.0 == bx + a && f.pos.2 == bz + b) {
                                    lost.push(f.clone());
                                }
                            }
                        }
                        seen.iter().rev().max_by_key(|s| s.1).map_or(0, |s| s.0)
                    };
                    let odd = (x + z & 1) as f64;
                    let shade = if color == 12 {
                        let d = (deep / (i * i)) as f64 * 0.1 + odd * 0.2;
                        if d < 0.5 { 2 } else if d > 0.9 { 0 } else { 1 }
                    } else {
                        let d = (high - above) * 4.0 / (i + 4) as f64 + (odd - 0.5) * 0.4;
                        if d > 0.6 { 2 } else if d < -0.6 { 0 } else { 1 }
                    };
                    above = high;
                    if z >= 0 && far < r * r && (far <= (r - 2) * (r - 2) || odd != 0.0) {
                        let c = color << 2 | shade;
                        if map.colors[(x + z * 128) as usize] != c {
                            again = true;
                            new.push((x as usize, z as usize, c));
                        }
                    }
                }
            }
        }
        // checkBanners
        for b in lost {
            if banner_at(g, dim, BlockPos::new(b.pos.0, b.pos.1, b.pos.2)).as_ref() != Some(&b) {
                let m = &mut g.state.maps[k];
                m.banners.retain(|x| *x != b);
                m.remove_mark(&banner_key(b.pos));
            }
        }
        if !new.is_empty() {
            let m = &mut g.state.maps[k];
            new.into_iter().for_each(|(x, z, c)| {
                m.set_color(x, z, c);
            });
            g.survival_dirty = true;
        }
    }

    /// `onCraftedPostProcess`: maps made larger or locked get data of their own.
    fn post_process(&self, g: &mut TenantInner, eid: i32) {
        let Some(p) = g.players.get(&eid) else { return };
        let due = |s: &ItemStack| map_id(s).is_some() && s.component("map_post_processing").is_some();
        let slots: Vec<usize> = (0..=p.inventory.slots.len()).filter(|k| due(p.inventory.slots.get(*k).unwrap_or(&p.inventory.cursor))).filter(|k| *k > 0).collect();
        for k in slots {
            let p = &g.players[&eid];
            let mut s = *p.inventory.slots.get(k).unwrap_or(&p.inventory.cursor);
            let lock = s.component("map_post_processing").is_some_and(|c| c.trim() == "0");
            let id = map_id(&s).unwrap_or(-1);
            s.remove_component("map_post_processing");
            if let Some(old) = g.map(id).cloned() {
                let next = g.state.map_ids;
                let new = if lock {
                    Map { id: next, locked: true, holders: Vec::new(), frames: Vec::new(), ..old }
                } else {
                    Map::fresh(next, Dimension::from_u8(old.dim), old.x, old.z, (old.scale + 1).min(4), old.tracking, old.unlimited)
                };
                g.new_map(new);
                s.set_component("map_id", &next.to_string());
            }
            if let Some(p) = g.players.get_mut(&eid) {
                match p.inventory.slots.get_mut(k) {
                    Some(x) => *x = s,
                    None => p.inventory.cursor = s,
                }
            }
        }
    }

    /// Maps found in chests lead somewhere: the item says where to look (`explore`) until somebody
    /// opens the chest.
    pub(crate) fn resolve_explorer(&self, g: &mut TenantInner, dim: Dimension, at: BlockPos, s: &ItemStack) -> Option<ItemStack> {
        let Some(Ok(Tag::Compound(c))) = s.component("atomic_explore").map(|c| parse_snbt(&c)) else { return None };
        let text = |c: &Compound, k: &str| c.get(k).and_then(Tag::as_str).unwrap_or("").trim_start_matches("minecraft:").to_string();
        let n = |k: &str, d: f64| c.get(k).and_then(Tag::as_f64).unwrap_or(d);
        let made = self.explorer_map(g, dim, at, &text(&c, "to"), &text(&c, "mark"), n("zoom", 2.0) as u8, n("radius", 50.0) as i32);
        let mut out = made.unwrap_or_else(|| ItemStack::new(atomic_data::item_id_by_name("map").unwrap_or(0) as i32, s.count));
        if let Some(name) = s.component("item_name") {
            out.set_component("item_name", &name);
        }
        Some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_line_up_with_a_grid() {
        let m = Map::fresh(0, Dimension::Overworld, 0, 0, 0, true, false);
        assert_eq!((m.x, m.z), (0, 0));
        let m = Map::fresh(0, Dimension::Overworld, 100, -70, 0, true, false);
        assert_eq!((m.x, m.z), (128, -128));
        let m = Map::fresh(0, Dimension::Overworld, 100, -70, 2, true, false);
        assert_eq!((m.x, m.z), (192, -320));
    }

    #[test]
    fn colours_survive_saving() {
        let mut m = Map::fresh(3, Dimension::Overworld, 0, 0, 1, true, false);
        m.set_color(5, 7, 40);
        m.set_color(127, 127, 9);
        let back: Map = serde_json::from_str(&serde_json::to_string(&m).unwrap()).unwrap();
        assert_eq!(back.colors[5 + 7 * 128], 40);
        assert_eq!(back.colors[16383], 9);
        assert_eq!(back.colors[0], 0);
    }
}

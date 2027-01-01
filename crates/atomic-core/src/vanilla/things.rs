//! Entities that are not alive: what clients are told about them, and the ones that only have NBT
//! and a clock (fireworks, evoker fangs, displays, clouds from commands).

use super::entity_state::{flag, schema};
use super::entity_tick::entity_move;
use super::nbt::{Compound, Tag};
use super::tracker::Entries;
use super::entity_tick::HitTarget;
use crate::mob_ai::{GenericEntity, VehicleKind};
use crate::tenant::{TenantInner, TenantRuntime};
use atomic_protocol::items::ItemStack;
use atomic_protocol::packets::{encode_entity_event, write_slot};
use atomic_protocol::types::{BlockPos, PacketWriter};
use atomic_world::physics::{clip_blocks, Aabb};
use atomic_world::section::SectionInterner;

const BYTE: i32 = 0;
const INT: i32 = 1;
const FLOAT: i32 = 3;
const STRING: i32 = 4;
const COMPONENT: i32 = 5;
const OPT_COMPONENT: i32 = 6;
const ITEM: i32 = 7;
const BOOL: i32 = 8;
const OPT_BLOCK_POS: i32 = 11;
const DIRECTION: i32 = 12;
const BLOCK_STATE: i32 = 14;
const OPT_BLOCK_STATE: i32 = 15;
const PARTICLE: i32 = 17;
const OPT_UNSIGNED_INT: i32 = 20;
const PAINTING_VARIANT: i32 = 30;
const VECTOR3: i32 = 33;
const QUATERNION: i32 = 34;

/// Entity data under construction; what clients assume anyway is left out.
struct Data<'a> {
    w: Entries,
    n: Option<&'a Compound>,
    defaults: &'a Compound,
}

impl Data<'_> {
    fn put(&mut self, i: u8, kind: i32, f: impl FnOnce(&mut PacketWriter)) {
        self.w.put(i, kind, f);
    }
    fn get(&self, k: &str) -> Option<&Tag> {
        self.n.and_then(|n| n.get(k)).or_else(|| self.defaults.get(k))
    }
    fn num(&self, k: &str, d: f64) -> f64 {
        self.get(k).and_then(Tag::as_f64).unwrap_or(d)
    }
    fn on(&self, k: &str) -> bool {
        self.num(k, 0.0) != 0.0
    }
    fn stack(&self, k: &str) -> ItemStack {
        self.get(k).and_then(Tag::as_compound).and_then(super::cmd_data::item_from_nbt).unwrap_or(ItemStack::EMPTY)
    }
    fn float(&mut self, i: u8, k: &str, d: f32) {
        let v = self.num(k, d as f64) as f32;
        if v != d {
            self.put(i, FLOAT, |w| w.write_f32(v));
        }
    }
    fn int(&mut self, i: u8, k: &str, d: i32) {
        let v = self.num(k, d as f64) as i32;
        if v != d {
            self.put(i, INT, |w| w.write_varint(v));
        }
    }
    fn bool(&mut self, i: u8, v: bool, d: bool) {
        if v != d {
            self.put(i, BOOL, |w| w.write_bool(v));
        }
    }
    fn byte(&mut self, i: u8, v: u8, d: u8) {
        if v != d {
            self.put(i, BYTE, |w| w.write_u8(v));
        }
    }
    fn item(&mut self, i: u8, s: ItemStack) {
        if !s.is_empty() {
            self.put(i, ITEM, |w| write_slot(w, s));
        }
    }
    fn word(&self, k: &str, l: &[&str]) -> u8 {
        let s = self.get(k).and_then(Tag::as_str).unwrap_or("");
        l.iter().position(|x| *x == s).unwrap_or(0) as u8
    }
}

/// `PotionContents.getColor` of `potion_contents` as NBT.
pub fn contents_color(t: Option<&Tag>) -> Option<i32> {
    let c = t.and_then(Tag::as_compound)?;
    if let Some(v) = c.get("custom_color").and_then(Tag::as_f64) {
        return Some(0xFF00_0000u32 as i32 | v as i32);
    }
    mixed(super::clouds::doses(c, 1.0).into_iter().filter(|d| d.flags & crate::combat::effect_flag::VISIBLE != 0).map(|d| (d.effect_id, d.amplifier)))
}

/// The mixed colour of the effects of a potion.
pub fn potion_color(potion: u8) -> Option<i32> {
    let p = atomic_data::POTIONS.iter().find(|p| p.id == potion)?;
    let l = &atomic_data::POTION_EFFECTS[p.effect_start as usize..p.effect_start as usize + p.effect_len as usize];
    mixed(l.iter().map(|e| (e.effect_id, e.amplifier)))
}

/// `Arrow.updateColor`: the colour of the potion of an item, if it has any.
pub fn item_color(s: &atomic_protocol::items::ItemStack) -> Option<i32> {
    match s.component("potion_contents") {
        Some(_) => Some(contents_color(Some(&Tag::Compound(super::clouds::contents_of(s)))).unwrap_or(NO_POTION)),
        None => s.potion().map(|p| potion_color(p).unwrap_or(NO_POTION)),
    }
}

/// `PotionContents.getColorOptional`
fn mixed(l: impl Iterator<Item = (u8, u8)>) -> Option<i32> {
    let mut sum = [0i32; 3];
    let mut n = 0;
    for (id, amplifier) in l {
        let c = atomic_data::STATUS_EFFECTS.iter().find(|d| d.id == id).map_or(0, |d| d.color) as i32;
        let k = amplifier as i32 + 1;
        for (i, s) in sum.iter_mut().enumerate() {
            *s += k * (c >> (16 - 8 * i) & 255);
        }
        n += k;
    }
    (n > 0).then(|| 0xFF00_0000u32 as i32 | sum[0] / n << 16 | sum[1] / n << 8 | sum[2] / n)
}

/// `BASE_POTION_COLOR`
pub const NO_POTION: i32 = -13_083_194;

/// Entity data of something not alive. `n` is its NBT as far as it is kept.
pub fn thing_data(kind: &str, n: Option<&Compound>) -> Vec<(u8, Vec<u8>)> {
    let mut d = Data { w: Entries::default(), n, defaults: &schema(kind).defaults };
    let kind = if kind.is_empty() { "arrow" } else { kind };
    if let Some(n) = n {
        let shared = (flag(n, "HasVisualFire") || d.num("Fire", 0.0) > 0.0) as u8 | (flag(n, "Invisible") as u8) << 5 | (flag(n, "Glowing") as u8) << 6;
        d.byte(0, shared, 0);
        d.int(1, "Air", 300);
        if let Some(c) = n.get("CustomName") {
            let t = super::server_state::component(c);
            d.put(2, OPT_COMPONENT, |w| {
                w.write_bool(true);
                t.write_nbt(w);
            });
        }
        for (i, k) in [(3, "CustomNameVisible"), (4, "Silent"), (5, "NoGravity")] {
            d.bool(i, flag(n, k), false);
        }
        d.int(7, "TicksFrozen", 0);
    }
    match kind {
        "item_frame" | "glow_item_frame" => {
            let f = d.num("Facing", 0.0) as i32;
            if f != 3 {
                d.put(8, DIRECTION, |w| w.write_varint(f));
            }
            d.item(9, d.stack("Item"));
            d.int(10, "ItemRotation", 0);
        }
        "painting" => {
            let f = hang_data(kind, n);
            if f != 3 {
                d.put(8, DIRECTION, |w| w.write_varint(f));
            }
            let v = d.get("variant").and_then(Tag::as_str).unwrap_or("").trim_start_matches("minecraft:").to_string();
            let i = atomic_world::vdata::list("painting_variant/").iter().position(|x| *x == v).unwrap_or(0) as i32;
            if i != 0 {
                d.put(9, PAINTING_VARIANT, |w| w.write_varint(i + 1));
            }
        }
        "item_display" | "block_display" | "text_display" => display_data(&mut d, kind),
        "interaction" => {
            d.float(8, "width", 1.0);
            d.float(9, "height", 1.0);
            d.bool(10, d.on("response"), false);
        }
        "area_effect_cloud" => {
            d.float(8, "Radius", 3.0);
            d.bool(9, d.num("Age", 0.0) < d.num("WaitTime", 20.0), false);
            let c = contents_color(d.get("potion_contents")).unwrap_or(NO_POTION);
            let own = d.get("custom_particle").and_then(Tag::as_compound).and_then(|c| c.get("type")).and_then(Tag::as_str);
            let own = own.and_then(|n| super::cmd_admin::particle_id(n.trim_start_matches("minecraft:")));
            d.put(10, PARTICLE, |w| match own {
                Some(p) => w.write_varint(p),
                None => {
                    w.write_varint(super::cmd_admin::particle_id("entity_effect").unwrap_or(0));
                    w.write_i32(c);
                }
            });
        }
        "end_crystal" => {
            if let Some(Tag::IntArray(p)) = d.get("beam_target").cloned() {
                if let [x, y, z] = p[..] {
                    d.put(8, OPT_BLOCK_POS, |w| {
                        w.write_bool(true);
                        w.write_position(BlockPos::new(x, y, z));
                    });
                }
            }
            d.bool(9, d.on("ShowBottom"), true);
        }
        "firework_rocket" => {
            d.item(8, d.stack("FireworksItem"));
            if let Some(v) = d.get("Attached").and_then(Tag::as_f64) {
                d.put(9, OPT_UNSIGNED_INT, |w| w.write_varint(v as i32 + 1));
            }
            d.bool(10, d.on("ShotAtAngle"), false);
        }
        "eye_of_ender" => d.item(8, d.stack("Item")),
        "ominous_item_spawner" => d.item(8, d.stack("item")),
        "tnt" => {
            // Most look like TNT, and there can be thousands: nothing is read for them.
            if let Some(b) = n.and_then(|n| n.get("block_state")) {
                let st = b.as_compound().and_then(super::entity_nbt::block_state_from_nbt).unwrap_or(0);
                if Some(st) != atomic_data::default_state_by_name("tnt") {
                    d.put(9, BLOCK_STATE, |w| w.write_varint(st as i32));
                }
            }
        }
        "spectral_arrow" | "arrow" | "trident" => {
            if kind == "arrow" {
                if let Some(c) = n.and_then(|n| n.get("item")).and_then(Tag::as_compound).and_then(|i| i.get("components")).and_then(Tag::as_compound) {
                    if let Some(c) = contents_color(c.get("minecraft:potion_contents")) {
                        d.put(11, INT, |w| w.write_varint(c));
                    }
                }
            }
        }
        k if k.ends_with("minecart") => {
            if let Some(st) = d.get("DisplayState").and_then(Tag::as_compound).and_then(super::entity_nbt::block_state_from_nbt) {
                d.put(11, OPT_BLOCK_STATE, |w| w.write_varint(st as i32));
            }
            if let Some(v) = d.get("DisplayOffset").and_then(Tag::as_f64) {
                d.put(12, INT, |w| w.write_varint(v as i32));
            }
            if k == "furnace_minecart" {
                d.bool(13, d.num("Fuel", 0.0) > 0.0, false);
            }
            if k == "command_block_minecart" {
                let c = d.get("Command").and_then(Tag::as_str).unwrap_or("").to_string();
                if !c.is_empty() {
                    d.put(13, STRING, |w| w.write_str(&c));
                }
                if let Some(t) = d.get("LastOutput").map(super::server_state::component) {
                    d.put(14, COMPONENT, |w| t.write_nbt(w));
                }
            }
        }
        _ => {}
    }
    d.w.0
}

fn display_data(d: &mut Data, kind: &str) {
    let start = d.num("start_interpolation", 0.0) as i32;
    d.put(8, INT, |w| w.write_varint(start));
    d.int(9, "interpolation_duration", 0);
    d.int(10, "teleport_duration", 0);
    let floats = |c: &Compound, k: &str| match c.get(k) {
        Some(Tag::List(l)) => l.iter().map(|v| v.as_f64().unwrap_or(0.0) as f32).collect::<Vec<_>>(),
        _ => Vec::new(),
    };
    if let Some(Tag::Compound(t)) = d.get("transformation").cloned() {
        for (i, k, kind, normal) in [
            (11, "translation", VECTOR3, &[0f32, 0.0, 0.0][..]),
            (12, "scale", VECTOR3, &[1.0, 1.0, 1.0]),
            (13, "left_rotation", QUATERNION, &[0.0, 0.0, 0.0, 1.0]),
            (14, "right_rotation", QUATERNION, &[0.0, 0.0, 0.0, 1.0]),
        ] {
            let v = floats(&t, k);
            if v.len() == normal.len() && v != normal {
                d.put(i, kind, |w| v.iter().for_each(|x| w.write_f32(*x)));
            }
        }
    }
    let b = d.word("billboard", &["fixed", "vertical", "horizontal", "center"]);
    d.byte(15, b, 0);
    if let Some(Tag::Compound(l)) = d.get("brightness") {
        let n = |k: &str| l.get(k).and_then(Tag::as_f64).unwrap_or(0.0) as i32;
        let v = n("block") << 4 | n("sky") << 20;
        d.put(16, INT, |w| w.write_varint(v));
    }
    for (i, k, normal) in [(17, "view_range", 1.0), (18, "shadow_radius", 0.0), (19, "shadow_strength", 1.0), (20, "width", 0.0), (21, "height", 0.0)] {
        d.float(i, k, normal);
    }
    d.int(22, "glow_color_override", -1);
    match kind {
        "item_display" => {
            d.item(23, d.stack("item"));
            const SHOWN: [&str; 9] = [
                "none", "thirdperson_lefthand", "thirdperson_righthand", "firstperson_lefthand", "firstperson_righthand", "head", "gui", "ground", "fixed",
            ];
            let v = d.word("item_display", &SHOWN);
            d.byte(24, v, 0);
        }
        "block_display" => {
            let st = d.get("block_state").and_then(Tag::as_compound).and_then(super::entity_nbt::block_state_from_nbt).unwrap_or(0);
            if st != 0 {
                d.put(23, BLOCK_STATE, |w| w.write_varint(st as i32));
            }
        }
        _ => {
            if let Some(t) = d.n.and_then(|n| n.get("text")) {
                let t = super::server_state::component(t);
                d.put(23, COMPONENT, |w| t.write_nbt(w));
            }
            d.int(24, "line_width", 200);
            d.int(25, "background", 0x4000_0000);
            let o = d.num("text_opacity", -1.0) as i8 as u8;
            d.byte(26, o, 255);
            let align = [0, 8, 16][d.word("alignment", &["center", "left", "right"]) as usize];
            let flags = d.on("shadow") as u8 | (d.on("see_through") as u8) << 1 | (d.on("default_background") as u8) << 2 | align;
            d.byte(27, flags, 0);
        }
    }
}

/// Which way something hung up faces, as a direction number.
pub fn hang_data(kind: &str, n: Option<&Compound>) -> i32 {
    let v = |k: &str| n.and_then(|n| n.get(k)).and_then(Tag::as_f64).unwrap_or(0.0) as i32;
    match kind {
        "item_frame" | "glow_item_frame" => v("Facing"),
        // 2D data value: south, west, north, east
        "painting" => [3, 4, 2, 5][v("facing") as usize % 4],
        _ => 0,
    }
}

impl GenericEntity {
    pub fn kind(&self) -> &'static str {
        atomic_data::entity_def(self.entity_type_id).map_or("", |d| d.name)
    }

    pub fn nbt_mut(&mut self) -> &mut Compound {
        self.nbt.get_or_insert_with(Default::default)
    }

    /// A number of its NBT, or what a new one has.
    pub fn value(&self, k: &str) -> f64 {
        let own = self.nbt.as_ref().and_then(|n| n.get(k)).or_else(|| schema(self.kind()).defaults.get(k));
        own.and_then(Tag::as_f64).unwrap_or(0.0)
    }
}

impl TenantRuntime {
    /// Everything that only counts its ticks.
    pub(crate) fn tick_things(&self, g: &mut TenantInner, interner: &SectionInterner) {
        let mut i = 0;
        while i < g.generic_entities.len() {
            let id = g.generic_entities[i].entity_id;
            let kind = g.generic_entities[i].kind();
            let keep = match kind {
                "firework_rocket" => self.tick_firework(g, i),
                "lightning_bolt" => self.tick_lightning(g, i, interner),
                "evoker_fangs" => self.tick_fangs(g, i),
                "fishing_bobber" => self.tick_hook(g, i),
                "area_effect_cloud" => self.tick_cloud(g, i),
                "eye_of_ender" => self.tick_eye(g, i),
                "end_crystal" => self.tick_crystal(g, i, interner),
                "ominous_item_spawner" => self.tick_ominous_item(g, i),
                "item_frame" | "glow_item_frame" | "painting" | "leash_knot" => {
                let e = &mut g.generic_entities[i];
                e.age += 1;
                if e.age % 101 == 0 {
                    self.hanging_falls(g, id);
                }
                true
            }
                _ => true,
            };
            // Ticking one may have removed others.
            let Some(k) = g.generic_entities.iter().position(|e| e.entity_id == id) else { continue };
            if keep {
                i = k + 1;
            } else {
                g.generic_entities.remove(k);
                i = k;
            }
        }
    }

    /// `EnderEyeItem.use`: flies towards the nearest stronghold.
    pub(crate) fn throw_eye(&self, g: &mut TenantInner, eid: i32, hand: u8) {
        let Some((dim, x, y, z)) = g.players.get(&eid).map(|p| (p.dimension, p.x, p.y, p.z)) else { return };
        g.world_for_mut(dim);
        let wanted = atomic_world::worldgen::data::tag_entries("worldgen/structure", "eye_of_ender_located");
        let found = g.world_for(dim).and_then(|w| {
            let s = w.source.generator()?;
            s.structures.locate(s, &wanted, x.floor() as i32, z.floor() as i32, 100)
        });
        let Some((to, _)) = found else { return };
        let from = [x, y + super::player_move::dims(&g.players[&eid]).1 * 0.5, z];
        let d = [to.x as f64 - from[0], to.z as f64 - from[2]];
        let len = (d[0] * d[0] + d[1] * d[1]).sqrt();
        let to = if len > 12.0 {
            [from[0] + d[0] / len * 12.0, from[1] + 8.0, from[2] + d[1] / len * 12.0]
        } else {
            [to.x as f64, to.y as f64, to.z as f64]
        };
        let lasts = g.world_for_mut(dim).rand_int(5) > 0;
        let mut s = self.hand_item(g, eid, hand);
        let used = s;
        s.count = 1;
        let mut n = Compound::new();
        n.put("Item", Tag::Compound(super::entity_nbt::item_nbt(&s)));
        // Relative to where it starts, in 1/4096 of a block
        let rel = |k: usize| ((to[k] - from[k]) * 4096.0).round() as i32;
        g.generic_entities.push(GenericEntity {
            entity_id: self.alloc_entity_id(),
            uuid: uuid::Uuid::new_v4(),
            entity_type_id: atomic_data::entity_id_by_name("eye_of_ender").unwrap_or(0),
            dimension: dim,
            x: from[0],
            y: from[1],
            z: from[2],
            yaw: 0.0,
            pitch: 0.0,
            vel: [0.0; 3],
            age: 0,
            state: [rel(0), rel(1), rel(2), lasts as i32, 1],
            collided: false,
            nbt: Some(Box::new(n)),
        });
        self.criterion(g, eid, "used_ender_eye", &|_, _, _| true);
        let pitch = 0.33 + g.world_for_mut(dim).rand_f32() * 0.17;
        g.play_sound(dim, (x, y, z), "entity.ender_eye.launch", 6, 1.0, pitch, None, self.compression());
        self.consume_hand(g, eid, hand);
        self.award_used(g, eid, &used);
    }

    /// `EyeOfEnder.tick`; false when it is over.
    fn tick_eye(&self, g: &mut TenantInner, i: usize) -> bool {
        let e = &mut g.generic_entities[i];
        let p = [e.x + e.vel[0], e.y + e.vel[1], e.z + e.vel[2]];
        if e.state[4] != 0 {
            // updateDeltaMovement; the target is kept relative to where the eye is.
            let to = [0, 1, 2].map(|k| [e.x, e.y, e.z][k] + e.state[k] as f64 / 4096.0);
            let d = [to[0] - p[0], to[2] - p[2]];
            let len = (d[0] * d[0] + d[1] * d[1]).sqrt();
            let flat = (e.vel[0] * e.vel[0] + e.vel[2] * e.vel[2]).sqrt();
            let mut v = flat + 0.0025 * (len - flat);
            let mut up = e.vel[1];
            if len < 1.0 {
                (v, up) = (v * 0.8, up * 0.8);
            }
            let want = if p[1] - e.vel[1] < to[1] { 1.0 } else { -1.0 };
            e.vel = [d[0] * v / len, up + (want - up) * 0.015, d[1] * v / len];
            for (k, t) in to.iter().enumerate() {
                e.state[k] = ((t - p[k]) * 4096.0).round() as i32;
            }
        }
        (e.x, e.y, e.z) = (p[0], p[1], p[2]);
        e.age += 1;
        if e.age <= 80 {
            return true;
        }
        let (dim, lasts) = (e.dimension, e.state[3] != 0);
        let item = e.nbt.as_ref().and_then(|n| n.get("Item")).and_then(Tag::as_compound).and_then(super::cmd_data::item_from_nbt);
        g.play_sound(dim, (p[0], p[1], p[2]), "entity.ender_eye.death", 6, 1.0, 1.0, None, self.compression());
        match item.filter(|_| lasts) {
            Some(s) => {
                self.spawn_dropped_item_locked(g, dim, s, p[0], p[1], p[2]);
            }
            None => {
                let b = atomic_protocol::types::BlockPos::new(p[0].floor() as i32, p[1].floor() as i32, p[2].floor() as i32);
                g.level_event(dim, 2003, b, 0, false, self.compression());
            }
        }
        false
    }

    /// `EvokerFangs.tick`; false when it is over.
    fn tick_fangs(&self, g: &mut TenantInner, i: usize) -> bool {
        let e = &mut g.generic_entities[i];
        let warmup = e.value("Warmup") as i32 - 1;
        e.nbt_mut().put("Warmup", Tag::Int(warmup));
        if warmup >= 0 {
            return true;
        }
        let (id, dim, p) = (e.entity_id, e.dimension, [e.x, e.y, e.z]);
        if e.age == 0 {
            // 22 ticks to live from here on
            e.age = 1;
            g.to_watchers(id, encode_entity_event(id, 4, self.compression()));
        }
        if warmup == -8 {
            let mut b = Aabb::of_entity(p[0], p[1], p[2], 0.5, 0.8);
            (b.min[0], b.min[2], b.max[0], b.max[2]) = (b.min[0] - 0.2, b.min[2] - 0.2, b.max[0] + 0.2, b.max[2] + 0.2);
            for t in self.living_in(g, dim, &b) {
                self.hurt_by_id(g, t, 6.0, "magic");
            }
        }
        let i = i.min(g.generic_entities.len() - 1);
        let e = &mut g.generic_entities[i];
        e.age += 1;
        e.age <= 23
    }

    /// Ids of players and mobs touching a box.
    pub(crate) fn living_in(&self, g: &TenantInner, dim: atomic_world::Dimension, b: &Aabb) -> Vec<i32> {
        let mut out: Vec<i32> = g
            .players
            .values()
            .filter(|p| p.dimension == dim && p.gamemode != 3 && !p.vitals.is_dead && super::player_move::bb(p).intersects(b))
            .map(|p| p.entity_id)
            .collect();
        out.extend(g.mobs.iter().filter(|m| m.dimension == dim && m.health > 0.0 && super::dispenser::mob_box(m).intersects(b)).map(|m| m.entity_id));
        out
    }

    pub(crate) fn hurt_by_id(&self, g: &mut TenantInner, id: i32, amount: f32, kind: &str) -> bool {
        let t = if g.players.contains_key(&id) {
            HitTarget::Player(id)
        } else {
            HitTarget::Mob(id)
        };
        self.hurt_target(g, t, amount, kind, &super::player_hurt::Blame::default())
    }

    /// `FireworkRocketEntity.tick`; false once it has exploded.
    fn tick_firework(&self, g: &mut TenantInner, i: usize) -> bool {
        let e = &g.generic_entities[i];
        let (id, dim) = (e.entity_id, e.dimension);
        let mut p = [e.x, e.y, e.z];
        let mut v = e.vel;
        let life = e.value("Life") as i32;
        let attached = e.nbt.as_ref().and_then(|n| n.get("Attached")).and_then(Tag::as_f64).map(|v| v as i32);
        let straight = e.value("ShotAtAngle") != 0.0;
        let mut hit = None;
        if let Some(by) = attached {
            let at = g.players.get(&by).map(|p| [p.x, p.y, p.z]).or_else(|| g.mobs.iter().find(|m| m.entity_id == by).map(|m| [m.x, m.y, m.z]));
            p = at.unwrap_or(p);
        } else {
            if !straight {
                let k = if e.collided { 1.0 } else { 1.15 };
                v = [v[0] * k, v[1] + 0.04, v[2] * k];
            }
            let to = [p[0] + v[0], p[1] + v[1], p[2] + v[2]];
            // ProjectileUtil.getHitResultOnMoveVector: a block, or something alive before it
            let w = g.world_for_mut(dim);
            let block = clip_blocks(w, p, to).map(|h| h.loc);
            let end = block.unwrap_or(to);
            let b = Aabb::of_entity(p[0], p[1], p[2], 0.25, 0.25).expand_towards([end[0] - p[0], end[1] - p[1], end[2] - p[2]]).inflate(1.0);
            let owner = life < 2;
            for t in self.living_in(g, dim, &b) {
                let bb = match g.players.get(&t) {
                    Some(p) => super::player_move::bb(p),
                    None => g.mobs.iter().find(|m| m.entity_id == t).map_or(b, super::dispenser::mob_box),
                };
                if !(owner && g.players.contains_key(&t)) && bb.inflate(0.3).clip(p, end).is_some() {
                    hit = Some(true);
                }
            }
            if hit.is_none() && block.is_some() {
                hit = Some(false);
            }
            let mut moved = v;
            let r = entity_move(g.world_for_mut(dim), &mut p, &mut moved, (0.25, 0.25), false);
            g.generic_entities[i].collided = r.horizontal_collision;
        }
        let e = &mut g.generic_entities[i];
        (e.x, e.y, e.z, e.vel) = (p[0], p[1], p[2], v);
        // Projectile.updateRotation
        let h = (v[0] * v[0] + v[2] * v[2]).sqrt();
        let want = [crate::mob::atan2(v[0], v[2]).to_degrees() as f32, crate::mob::atan2(v[1], h).to_degrees() as f32];
        let turn = |a: f32, b: f32| {
            let mut a = a;
            while b - a < -180.0 {
                a -= 360.0;
            }
            while b - a >= 180.0 {
                a += 360.0;
            }
            a + 0.2 * (b - a)
        };
        (e.yaw, e.pitch) = (turn(e.yaw, want[0]), turn(e.pitch, want[1]));
        let n = e.nbt_mut();
        n.put("Life", Tag::Int(life + 1)).put("HasBeenShot", Tag::Byte(1)).put("LeftOwner", Tag::Byte(1));
        let silent = flag(n, "Silent");
        let lifetime = g.generic_entities[i].value("LifeTime") as i32;
        if life == 0 && !silent {
            g.play_sound(dim, (p[0], p[1], p[2]), "entity.firework_rocket.launch", 8, 3.0, 1.0, None, self.compression());
        }
        let bursts = self.bursts(&g.generic_entities[i]);
        if life + 1 <= lifetime && !(hit == Some(true) || hit == Some(false) && bursts > 0) {
            return true;
        }
        g.to_watchers(id, encode_entity_event(id, 17, self.compression()));
        if bursts > 0 {
            let f = 5.0 + bursts as f32 * 2.0;
            if let Some(a) = attached {
                self.hurt_by_id(g, a, f, "fireworks");
            }
            for t in self.living_in(g, dim, &Aabb::of_entity(p[0], p[1], p[2], 0.25, 0.25).inflate(5.0)) {
                if Some(t) == attached {
                    continue;
                }
                let (at, h) = match g.players.get(&t) {
                    Some(p) => ([p.x, p.y, p.z], super::player_move::dims(p).1),
                    None => match g.mobs.iter().find(|m| m.entity_id == t) {
                        Some(m) => ([m.x, m.y, m.z], crate::mob::dims(m).1),
                        None => continue,
                    },
                };
                let dist = (0..3).map(|k| (at[k] - p[k]).powi(2)).sum::<f64>().sqrt();
                if dist > 5.0 {
                    continue;
                }
                let w = g.world_for_mut(dim);
                if (0..2).any(|k| clip_blocks(w, p, [at[0], at[1] + h * 0.5 * k as f64, at[2]]).is_none()) {
                    self.hurt_by_id(g, t, f * ((5.0 - dist) / 5.0).sqrt() as f32, "fireworks");
                }
            }
        }
        false
    }

    /// Stars in a rocket.
    fn bursts(&self, e: &GenericEntity) -> usize {
        let l = e.nbt.as_ref().and_then(|n| n.get("FireworksItem")).and_then(Tag::as_compound).and_then(|i| i.get("components"));
        let f = l.and_then(Tag::as_compound).and_then(|c| c.get("minecraft:fireworks")).and_then(Tag::as_compound);
        match f.and_then(|f| f.get("explosions")) {
            Some(Tag::List(l)) => l.len(),
            _ => 0,
        }
    }

    /// `FireworkRocketEntity` from an item: how long it flies follows from its gunpowder.
    pub(crate) fn launch_firework(&self, g: &mut TenantInner, dim: atomic_world::Dimension, at: [f64; 3], item: &ItemStack, attached: Option<i32>, vel: Option<[f64; 3]>) {
        let mut n = Compound::new();
        n.put("FireworksItem", Tag::Compound(super::entity_nbt::item_nbt(&super::container::one(item))));
        let flight = n
            .get("FireworksItem")
            .and_then(Tag::as_compound)
            .and_then(|c| c.get("components"))
            .and_then(Tag::as_compound)
            .and_then(|c| c.get("minecraft:fireworks"))
            .and_then(Tag::as_compound)
            .map_or(1, |f| 1 + f.get("flight_duration").and_then(Tag::as_f64).unwrap_or(0.0) as i32);
        let w = g.world_for_mut(dim);
        let life = 10 * flight + w.rand_int(6) as i32 + w.rand_int(7) as i32;
        let mut tri = || 0.002_297 * (w.rand_f32() as f64 - w.rand_f32() as f64);
        let v = vel.unwrap_or([tri(), 0.05, tri()]);
        n.put("LifeTime", Tag::Int(life));
        n.put("Motion", Tag::List(v.iter().map(|x| Tag::Double(*x)).collect()));
        if vel.is_some() {
            n.put("ShotAtAngle", Tag::Byte(1));
        }
        if let Some(id) = self.load_entity(g, "firework_rocket", uuid::Uuid::new_v4(), dim, at, &n) {
            if let (Some(a), Some(e)) = (attached, g.generic_entities.iter_mut().find(|e| e.entity_id == id)) {
                e.nbt_mut().put("Attached", Tag::Int(a));
            }
        }
    }

    /// Fuel, fuses and spawners of minecarts.
    pub(crate) fn tick_minecarts(&self, g: &mut TenantInner, interner: &SectionInterner) {
        use VehicleKind::*;
        let awake = |v: &&crate::mob_ai::VehicleEntity| g.world_for(v.dimension).is_none_or(|w| w.awake(v.x, v.z));
        let ids: Vec<(i32, VehicleKind)> =
            g.vehicles.iter().filter(|v| matches!(v.kind, TntMinecart | SpawnerMinecart)).filter(awake).map(|v| (v.entity_id, v.kind)).collect();
        for (id, kind) in ids {
            let num = |g: &TenantInner, k: &str, d: f64| g.extras.get(&id).and_then(|n| n.get(k)).and_then(Tag::as_f64).unwrap_or(d);
            match kind {
                TntMinecart => {
                    let fuse = num(g, "fuse", -1.0) as i32;
                    if fuse > 0 {
                        if let Some(n) = g.extras.get_mut(&id) {
                            n.put("fuse", Tag::Int(fuse - 1));
                        }
                    }
                    let Some(v) = g.vehicles.iter().find(|v| v.entity_id == id) else { continue };
                    let speed = v.vx * v.vx + v.vz * v.vz;
                    if fuse == 0 || v.phys.collided && speed >= 0.01f32 as f64 {
                        self.explode_minecart(g, id, speed, None, interner);
                    }
                }
                _ => {
                    let Some(v) = g.vehicles.iter().find(|v| v.entity_id == id) else { continue };
                    let pos = BlockPos::new(v.x.floor() as i32, v.y.floor() as i32, v.z.floor() as i32);
                    self.tick_spawner(g, v.dimension, pos, Some(id));
                }
            }
        }
    }

    /// `MinecartTNT.explode`, set off by whoever shot it
    pub(crate) fn explode_minecart(
        &self,
        g: &mut TenantInner,
        id: i32,
        speed: f64,
        by: Option<i32>,
        interner: &SectionInterner,
    ) {
        let Some(i) = g.vehicles.iter().position(|v| v.entity_id == id) else { return };
        let num = |k: &str, d: f64| g.extras.get(&id).and_then(|n| n.get(k)).and_then(Tag::as_f64).unwrap_or(d);
        let primed = num("fuse", -1.0) >= 0.0;
        let (base, factor) = (num("explosion_power", 4.0), num("explosion_speed_factor", 1.0));
        if !g.rules(g.vehicles[i].dimension).get_bool(super::gamerules::rule::TNT_EXPLODES) {
            if primed {
                g.vehicles.remove(i);
            }
            return;
        }
        let v = &g.vehicles[i];
        let (dim, at) = (v.dimension, (v.x, v.y, v.z));
        let r = g.world_for_mut(dim).rand_f32() as f64;
        let power = base + factor * r * 1.5 * speed.sqrt().min(5.0);
        let tnt = super::blast::Blast::new(power as f32, super::blast::Interaction::Tnt).by(by);
        let b = super::blast::Blast { source: Some(id), spares_rails: primed, ..tnt };
        self.explode(g, dim, at, b, interner);
        g.vehicles.retain(|v| v.entity_id != id);
    }

    /// `MinecartTNT.primeFuse`
    pub(crate) fn prime_minecart(&self, g: &mut TenantInner, id: i32) {
        let lit = g.extras.get(&id).and_then(|n| n.get("fuse")).and_then(Tag::as_f64).unwrap_or(-1.0) >= 0.0;
        let Some(v) = g.vehicles.iter().find(|v| v.entity_id == id) else { return };
        if lit || !g.rules(v.dimension).get_bool(super::gamerules::rule::TNT_EXPLODES) {
            return;
        }
        let (dim, at) = (v.dimension, (v.x, v.y, v.z));
        g.extras.entry(id).or_default().put("fuse", Tag::Int(80));
        g.to_watchers(id, encode_entity_event(id, 10, self.compression()));
        g.play_sound(dim, at, "entity.tnt.primed", 4, 1.0, 1.0, None, self.compression());
    }
}

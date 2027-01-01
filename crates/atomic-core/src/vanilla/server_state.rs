//! State of a world that only commands touch: teams, boss bars, the world border, force loaded
//! chunks. Everything is empty by default and costs a null-ish box per tenant.

use super::nbt::{parse_snbt, Compound, Tag};
use atomic_protocol::ids::play_cb;
use atomic_protocol::text::Text;
use atomic_protocol::types::{build_packet, PacketWriter};
use bytes::Bytes;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// A text component kept as SNBT.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Comp(pub String);

impl Comp {
    pub fn lit(s: &str) -> Self {
        Comp(super::nbt::to_snbt(&Tag::String(s.to_string())))
    }

    pub fn text(&self) -> Text {
        parse_snbt(&self.0).map_or_else(|_| Text::lit(self.0.clone()), |t| component(&t))
    }
}

/// Custom names are kept as their text, or as SNBT when there is more to them.
pub fn raw_name(t: &Tag) -> String {
    match t {
        Tag::String(s) => s.clone(),
        other => super::nbt::to_snbt(other),
    }
}

/// The NBT of a name kept by [`raw_name`].
pub fn name_tag(raw: &str) -> Tag {
    match raw.starts_with(['{', '[']).then(|| parse_snbt(raw)) {
        Some(Ok(t @ (Tag::Compound(_) | Tag::List(_)))) => t,
        _ => Tag::String(raw.to_string()),
    }
}

/// `ComponentSerialization`: a component from its NBT form.
pub fn component(t: &Tag) -> Text {
    match t {
        Tag::String(s) => Text::lit(s.clone()),
        Tag::List(_) => component(&Tag::Compound(super::resolve::whole(t.clone()))),
        Tag::Compound(c) => {
            let mut body = Vec::new();
            t.write_payload(&mut body);
            body.pop(); // the end tag is written by the component writer
            Text::Raw { body, plain: plain(c) }
        }
        other => Text::lit(super::nbt::pretty(other)),
    }
}

fn plain(c: &Compound) -> String {
    let mut out = String::new();
    if let Some(t) = c.get("text").and_then(Tag::as_str) {
        out.push_str(t);
    }
    if let Some(k) = c.get("translate").and_then(Tag::as_str) {
        out.push_str(k);
    }
    if let Some(Tag::List(l)) = c.get("extra") {
        l.iter().for_each(|e| out.push_str(&component(e).to_plain()));
    }
    out
}

/// `PlayerTeam`
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Team {
    pub name: String,
    pub display: Comp,
    /// `ChatFormatting` id; 21 is reset.
    pub color: u8,
    pub friendly_fire: bool,
    pub see_invisible: bool,
    /// always, never, hideForOtherTeams, hideForOwnTeam
    pub nametag: u8,
    pub death: u8,
    /// always, never, pushOtherTeams, pushOwnTeam
    pub collision: u8,
    pub prefix: Comp,
    pub suffix: Comp,
    pub members: Vec<String>,
}

impl Team {
    pub fn new(name: &str) -> Self {
        Team {
            name: name.to_string(),
            display: Comp::lit(name),
            color: 21,
            friendly_fire: true,
            see_invisible: true,
            nametag: 0,
            death: 0,
            collision: 0,
            prefix: Comp::lit(""),
            suffix: Comp::lit(""),
            members: Vec::new(),
        }
    }

    pub fn shown(&self) -> Text {
        let t = Text::tr("chat.square_brackets", vec![self.display.text().insertion(&self.name).hover_text(&Text::lit(&self.name))]);
        match self.color {
            c if (c as usize) < 16 => t.color(FORMATS[c as usize]),
            _ => t,
        }
    }

    fn write_options(&self, w: &mut PacketWriter) {
        self.display.text().write_nbt(w);
        w.write_u8(self.friendly_fire as u8 | (self.see_invisible as u8) << 1);
        w.write_varint(self.nametag as i32);
        w.write_varint(self.collision as i32);
        w.write_varint(self.color as i32);
        self.prefix.text().write_nbt(w);
        self.suffix.text().write_nbt(w);
    }

    /// `ClientboundSetPlayerTeamPacket`: 0 add, 1 remove, 2 change, 3 join, 4 leave.
    pub fn packet(&self, method: u8, who: &[String], comp: Option<usize>) -> Bytes {
        build_packet(play_cb::SET_PLAYER_TEAM, comp, |w| {
            w.write_str(&self.name);
            w.write_u8(method);
            if method == 0 || method == 2 {
                self.write_options(w);
            }
            if matches!(method, 0 | 3 | 4) {
                w.write_varint(who.len() as i32);
                who.iter().for_each(|n| w.write_str(n));
            }
        })
    }
}

pub const FORMATS: [&str; 22] = [
    "black", "dark_blue", "dark_green", "dark_aqua", "dark_red", "dark_purple", "gold", "gray", "dark_gray", "blue", "green", "aqua", "red",
    "light_purple", "yellow", "white", "obfuscated", "bold", "strikethrough", "underline", "italic", "reset",
];
/// `ChatFormatting.getColor` of the colours.
pub const FORMAT_COLORS: [u32; 16] = [
    0x000000, 0x0000AA, 0x00AA00, 0x00AAAA, 0xAA0000, 0xAA00AA, 0xFFAA00, 0xAAAAAA, 0x555555, 0x5555FF, 0x55FF55, 0x55FFFF, 0xFF5555,
    0xFF55FF, 0xFFFF55, 0xFFFFFF,
];
pub const VISIBILITY: [&str; 4] = ["always", "never", "hideForOtherTeams", "hideForOwnTeam"];
pub const COLLISION: [&str; 4] = ["always", "never", "pushOtherTeams", "pushOwnTeam"];

/// Iteration order of a fastutil `Object2ObjectOpenHashMap` holding `keys`, inserted in order.
pub fn fastutil_order(keys: &[&str]) -> Vec<usize> {
    let mut size = 16usize;
    while keys.len() as f32 > size as f32 * 0.75 {
        size *= 2;
    }
    let mut table: Vec<Option<usize>> = vec![None; size];
    for (i, k) in keys.iter().enumerate() {
        // HashCommon.mix
        let h = (super::nbt::java_string_hash(k) as u32).wrapping_mul(0x9E37_79B9);
        let mut p = (h ^ (h >> 16)) as usize & (size - 1);
        while table[p].is_some() {
            p = (p + 1) & (size - 1);
        }
        table[p] = Some(i);
    }
    table.into_iter().rev().flatten().collect()
}

/// Iteration order of a `java.util.HashMap` with `ResourceLocation` keys (`namespace:path`).
pub fn location_order(keys: &[&str]) -> Vec<usize> {
    let mut size = 16usize;
    while keys.len() as f32 > size as f32 * 0.75 {
        size *= 2;
    }
    let bucket = |k: &str| {
        let (ns, path) = k.split_once(':').unwrap_or(("minecraft", k));
        let h = super::nbt::java_string_hash(ns).wrapping_mul(31).wrapping_add(super::nbt::java_string_hash(path)) as u32;
        (h ^ (h >> 16)) as usize & (size - 1)
    };
    let mut l: Vec<usize> = (0..keys.len()).collect();
    l.sort_by_key(|i| bucket(keys[*i]));
    l
}

/// `CustomBossEvent`
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BossBar {
    pub id: String,
    pub uuid: Uuid,
    pub name: Comp,
    pub color: u8,
    pub style: u8,
    pub value: i32,
    pub max: i32,
    pub visible: bool,
    pub players: Vec<Uuid>,
}

pub const BAR_COLORS: [&str; 7] = ["pink", "blue", "red", "green", "yellow", "purple", "white"];
pub const BAR_STYLES: [&str; 5] = ["progress", "notched_6", "notched_10", "notched_12", "notched_20"];

impl BossBar {
    pub fn progress(&self) -> f32 {
        (self.value as f32 / self.max.max(1) as f32).clamp(0.0, 1.0)
    }

    pub fn shown(&self) -> Text {
        let color = ["red", "blue", "dark_red", "green", "yellow", "dark_blue", "white"][self.color as usize % 7];
        Text::tr("chat.square_brackets", vec![self.name.text()]).color(color).hover_text(&Text::lit(&self.id)).insertion(&self.id)
    }

    /// 0 add, 1 remove, 2 progress, 3 name, 4 style.
    pub fn packet(&self, op: i32, comp: Option<usize>) -> Bytes {
        build_packet(play_cb::BOSS_EVENT, comp, |w| {
            w.write_uuid(self.uuid);
            w.write_varint(op);
            if op == 0 || op == 3 {
                self.name.text().write_nbt(w);
            }
            if op == 0 || op == 2 {
                w.write_f32(self.progress());
            }
            if op == 0 || op == 4 {
                w.write_varint(self.color as i32);
                w.write_varint(self.style as i32);
            }
            if op == 0 {
                w.write_u8(0);
            }
        })
    }
}

/// `WorldBorder` of a World, shared by its dimensions.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Border {
    pub x: f64,
    pub z: f64,
    /// Size at the start of a change, the final size, and when it runs (Unix milliseconds).
    pub from: f64,
    pub to: f64,
    pub start: u64,
    pub end: u64,
    pub damage: f64,
    pub buffer: f64,
    pub warning_time: i32,
    pub warning_blocks: i32,
}

pub const MAX_BORDER: f64 = 5.999_997E7f32 as f64;

pub fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

impl Default for Border {
    fn default() -> Self {
        Border { x: 0.0, z: 0.0, from: MAX_BORDER, to: MAX_BORDER, start: 0, end: 0, damage: 0.2, buffer: 5.0, warning_time: 15, warning_blocks: 5 }
    }
}

impl Border {
    pub fn size(&self) -> f64 {
        let now = now_ms();
        if now >= self.end {
            self.to
        } else {
            self.from + (self.to - self.from) * now.saturating_sub(self.start) as f64 / (self.end - self.start) as f64
        }
    }

    pub fn left_ms(&self) -> i64 {
        self.end.saturating_sub(now_ms()) as i64
    }

    /// `getDistanceToBorder`: negative outside.
    pub fn distance(&self, x: f64, z: f64) -> f64 {
        let h = self.size() / 2.0;
        (z - (self.z - h)).min(self.z + h - z).min(x - (self.x - h)).min(self.x + h - x)
    }

    pub fn holds(&self, x: f64, z: f64) -> bool {
        let h = self.size() / 2.0;
        let within = |v: f64, mid: f64| v >= mid - h && v < mid + h;
        within(x, self.x) && within(z, self.z)
    }

    pub fn initialize(&self, comp: Option<usize>) -> Bytes {
        build_packet(play_cb::INITIALIZE_BORDER, comp, |w| {
            w.write_f64(self.x);
            w.write_f64(self.z);
            w.write_f64(self.size());
            w.write_f64(self.to);
            w.write_varlong(self.left_ms());
            w.write_varint(29_999_984);
            w.write_varint(self.warning_blocks);
            w.write_varint(self.warning_time);
        })
    }
}

/// What commands set up beyond the world itself.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ServerState {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub teams: Vec<Team>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bars: Vec<BossBar>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub border: Option<Border>,
    /// Force loaded chunks as (dimension, x, z).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub forced: Vec<(atomic_world::Dimension, i32, i32)>,
    #[serde(default)]
    pub idle_timeout: i32,
    /// Objectives `(name, criteria, display name)` and scores.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub objectives: Vec<(String, String, String)>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub scores: Vec<(String, String, i32)>,
    #[serde(default)]
    pub board: super::scoreboard::Scoreboard,
    #[serde(default)]
    pub weather: super::weather::Weather,
    /// Somebody chose the time while the sun stands still.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub time_chosen: bool,
    /// Biomes changed by commands: dimension, chunk, section, one name or 64.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub painted: Vec<(u8, i32, i32, u8, Vec<String>)>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub raids: Vec<crate::mob::raids::Raid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fight: Option<Box<crate::mob::fight::Fight>>,
    #[serde(default)]
    pub raid_ids: i32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub maps: Vec<super::maps::Map>,
    #[serde(default)]
    pub map_ids: i32,
    /// `CommandStorage`
    #[serde(default, skip_serializing_if = "Vec::is_empty", with = "snbt_list")]
    pub storage: Vec<(String, super::nbt::Compound)>,
    #[serde(default, skip_serializing_if = "super::datapacks::Choice::is_empty")]
    pub packs: super::datapacks::Choice,
    /// `TimerQueue`: when which function or tag runs, in this order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub timers: Vec<(i64, String)>,
}

/// Compounds as text.
mod snbt_list {
    use super::super::nbt::{parse_snbt_compound, to_snbt, Compound, Tag};
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    pub fn serialize<S: Serializer>(l: &[(String, Compound)], s: S) -> Result<S::Ok, S::Error> {
        l.iter().map(|(k, c)| (k, to_snbt(&Tag::Compound(c.clone())))).collect::<Vec<_>>().serialize(s)
    }

    pub fn deserialize<'d, D: Deserializer<'d>>(d: D) -> Result<Vec<(String, Compound)>, D::Error> {
        let l = Vec::<(String, String)>::deserialize(d)?;
        Ok(l.into_iter().filter_map(|(k, v)| Some((k, parse_snbt_compound(&v).ok()?))).collect())
    }
}

impl ServerState {
    pub fn team_of(&self, who: &str) -> Option<&Team> {
        self.teams.iter().find(|t| t.members.iter().any(|m| m == who))
    }

    pub fn is_empty(&self) -> bool {
        self.teams.is_empty()
            && self.bars.is_empty()
            && self.border.is_none()
            && self.forced.is_empty()
            && self.idle_timeout == 0
            && self.objectives.is_empty()
            && self.scores.is_empty()
            && self.board.is_empty()
            && self.painted.is_empty()
            && self.weather == Default::default()
            && !self.time_chosen
            && self.storage.is_empty()
            && self.raids.is_empty()
            && self.fight.is_none()
            && self.map_ids == 0
            && self.packs.is_empty()
            && self.timers.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_corner_of_a_block_decides_whether_it_is_in_the_border() {
        // `/worldborder center 160 0` and `/worldborder set 10`
        let border = Border { x: 160.5, z: 0.5, from: 10.0, to: 10.0, ..Border::default() };
        let within = |x: i32, z: i32| border.holds(x as f64, z as f64);
        assert!(within(165, 0) && within(156, 0) && within(160, 5) && within(160, -4));
        assert!(!within(166, 0) && !within(155, 0) && !within(160, 6) && !within(160, -5));
        assert!(Border::default().holds(29_999_983.0, 0.0));
    }
}

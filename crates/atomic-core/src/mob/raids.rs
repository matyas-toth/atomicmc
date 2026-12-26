//! `Raids` and `Raid`: illagers coming for a village after somebody with an ill omen, wave after wave.
//! Which raid somebody belongs to is noted with the raider itself (`RaidId`, `Wave`), so a world
//! without raids has nothing to keep.

use super::birth::{be_born, Group, Reason};
use super::spawner::placement_ok;
use super::{cos, sin, Rng};
use crate::combat::{effect_flag, effect_id, ActiveEffect};
use crate::mob_ai::WorldMob;
use crate::tenant::{TenantInner, TenantRuntime};
use crate::vanilla::gamerules::rule;
use crate::vanilla::nbt::Tag;
use atomic_protocol::ids::play_cb;
use atomic_protocol::items::ItemStack;
use atomic_protocol::text::Text;
use atomic_protocol::types::{build_packet, BlockPos};
use atomic_world::poi::Occupancy;
use atomic_world::section::SectionInterner;
use atomic_world::vredstone::{rel, Dir};
use atomic_world::worldgen::level::HeightmapKind;
use atomic_world::{blocks, loot, ChunkPos, Dimension};
use bytes::Bytes;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Status {
    Ongoing,
    Victory,
    Loss,
    Stopped,
}

/// `ServerBossEvent` of a raid.
#[derive(Debug, Clone)]
pub(super) struct Bar {
    uuid: Uuid,
    name: Text,
    progress: f32,
    visible: bool,
    pub(super) players: Vec<i32>,
    /// Colour, notches and flags
    look: (i32, i32, u8),
}

impl Default for Bar {
    fn default() -> Self {
        Bar { uuid: Uuid::new_v4(), name: raid_name(), progress: 0.0, visible: true, players: Vec::new(), look: (2, 2, 0) }
    }
}

fn raid_name() -> Text {
    Text::tr("event.minecraft.raid", vec![])
}

impl Bar {
    /// Pink, in one piece, with music and fog
    pub(super) fn of_dragon() -> Self {
        Bar { name: Text::tr("entity.minecraft.ender_dragon", vec![]), progress: 1.0, look: (0, 0, 6), ..Bar::default() }
    }

    /// 0 add, 1 remove, 2 progress, 3 name.
    fn packet(&self, op: i32, comp: Option<usize>) -> Bytes {
        build_packet(play_cb::BOSS_EVENT, comp, |w| {
            w.write_uuid(self.uuid);
            w.write_varint(op);
            if op == 0 || op == 3 {
                self.name.write_nbt(w);
            }
            if op == 0 || op == 2 {
                w.write_f32(self.progress);
            }
            if op == 0 {
                w.write_varint(self.look.0);
                w.write_varint(self.look.1);
                w.write_u8(self.look.2);
            }
        })
    }

    fn tell(&self, g: &TenantInner, op: i32, comp: Option<usize>) {
        let p = self.packet(op, comp);
        for id in &self.players {
            if let Some(o) = g.players.get(id) {
                let _ = o.tx.try_send(p.clone());
            }
        }
    }

    pub(super) fn set_progress(&mut self, g: &TenantInner, v: f32, comp: Option<usize>) {
        if v != self.progress {
            self.progress = v;
            if self.visible {
                self.tell(g, 2, comp);
            }
        }
    }

    pub(super) fn set_name(&mut self, g: &TenantInner, v: Text, comp: Option<usize>) {
        if v != self.name {
            self.name = v;
            if self.visible {
                self.tell(g, 3, comp);
            }
        }
    }

    pub(super) fn set_visible(&mut self, g: &TenantInner, v: bool, comp: Option<usize>) {
        if v != self.visible {
            self.visible = v;
            self.tell(g, if v { 0 } else { 1 }, comp);
        }
    }

    pub(super) fn set_players(&mut self, g: &TenantInner, now: Vec<i32>, comp: Option<usize>) {
        let tell = |id: &i32, op: i32| {
            if let Some(o) = g.players.get(id).filter(|_| self.visible) {
                let _ = o.tx.try_send(self.packet(op, comp));
            }
        };
        now.iter().filter(|p| !self.players.contains(p)).for_each(|p| tell(p, 0));
        self.players.iter().filter(|p| !now.contains(p)).for_each(|p| tell(p, 1));
        self.players = now;
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Raid {
    pub id: i32,
    dim: u8,
    center: (i32, i32, i32),
    started: bool,
    active: bool,
    ticks: i64,
    pub omen: i32,
    pub groups: i32,
    cooldown: i32,
    after: i32,
    total_health: f32,
    waves: i32,
    pub status: Status,
    heroes: Vec<Uuid>,
    /// Who leads which wave.
    #[serde(skip)]
    pub leaders: Vec<(i32, i32)>,
    #[serde(skip)]
    spawn_at: Option<BlockPos>,
    /// Raiders that have strayed, and for how long.
    #[serde(skip)]
    astray: Vec<(i32, i32)>,
    #[serde(skip)]
    celebrating: i32,
    #[serde(skip)]
    bar: Bar,
}

/// `Raid.RaiderType`: how many come with each wave.
const RAIDERS: [(&str, [i32; 8]); 5] = [
    ("vindicator", [0, 0, 2, 0, 1, 4, 2, 5]),
    ("evoker", [0, 0, 0, 0, 0, 1, 1, 2]),
    ("pillager", [0, 4, 3, 3, 4, 4, 4, 2]),
    ("witch", [0, 0, 0, 0, 3, 0, 0, 1]),
    ("ravager", [0, 0, 0, 1, 0, 1, 0, 2]),
];

/// `Raid.getNumGroups`
fn waves(difficulty: u8) -> i32 {
    [0, 3, 5, 7][difficulty as usize & 3]
}

fn dist2(a: BlockPos, b: BlockPos) -> f64 {
    let d = |x: i32, y: i32| ((x - y) as f64).powi(2);
    d(a.x, b.x) + d(a.y, b.y) + d(a.z, b.z)
}

pub fn is_raider(n: &str) -> bool {
    matches!(n, "evoker" | "illusioner" | "pillager" | "ravager" | "vindicator" | "witch")
}

/// What a raider's NBT says about it.
pub fn note(m: &WorldMob, k: &str) -> Option<i32> {
    m.keep.as_ref()?.nbt.as_ref()?.get(k).and_then(Tag::as_f64).map(|v| v as i32)
}

pub fn set_note(m: &mut WorldMob, k: &str, v: Tag) {
    m.keep_mut().nbt.get_or_insert_with(Default::default).put(k, v);
}

pub fn forget(m: &mut WorldMob, k: &str) {
    if let Some(n) = m.keep.as_mut().and_then(|k| k.nbt.as_mut()) {
        n.remove(k);
    }
}

pub fn is_banner(s: &ItemStack) -> bool {
    !s.is_empty() && *s == crate::vanilla::cmd_items::ominous_banner()
}

fn block_of(m: &WorldMob) -> BlockPos {
    BlockPos::new(m.x.floor() as i32, m.y.floor() as i32, m.z.floor() as i32)
}

impl Raid {
    pub fn center(&self) -> BlockPos {
        BlockPos::new(self.center.0, self.center.1, self.center.2)
    }

    pub fn dim(&self) -> Dimension {
        [Dimension::Overworld, Dimension::TheNether, Dimension::TheEnd].into_iter().find(|d| *d as u8 == self.dim).unwrap_or(Dimension::Overworld)
    }

    pub fn over(&self) -> bool {
        matches!(self.status, Status::Victory | Status::Loss)
    }

    pub fn active(&self) -> bool {
        self.active
    }

    fn more_waves(&self) -> bool {
        if self.omen > 1 { self.groups <= self.waves } else { self.groups != self.waves }
    }

    /// `getEnchantOdds`
    fn odds(&self) -> f32 {
        match self.omen {
            2 => 0.1,
            3 => 0.25,
            4 => 0.5,
            5 => 0.75,
            _ => 0.0,
        }
    }

    fn stop(&mut self, g: &TenantInner, comp: Option<usize>) {
        self.active = false;
        self.bar.set_players(g, Vec::new(), comp);
        self.status = Status::Stopped;
    }

    fn update_bar(&mut self, g: &TenantInner, comp: Option<usize>) {
        let left: f32 = g.mobs.iter().filter(|m| m.health > 0.0 && note(m, "RaidId") == Some(self.id)).map(|m| m.health).sum();
        let v = left / self.total_health;
        self.bar.set_progress(g, if v.is_nan() { 0.0 } else { v.clamp(0.0, 1.0) }, comp);
    }
}

impl TenantInner {
    /// `ServerLevel.getRaidAt`
    pub fn raid_at(&self, dim: Dimension, p: BlockPos) -> Option<&Raid> {
        let l = self.state.raids.iter().filter(|r| r.active && r.dim == dim as u8 && dist2(r.center(), p) < 9216.0);
        l.min_by(|a, b| dist2(a.center(), p).total_cmp(&dist2(b.center(), p)))
    }

    /// `Raider.getCurrentRaid`
    pub fn raid_of(&self, m: &WorldMob) -> Option<&Raid> {
        if self.state.raids.is_empty() {
            return None;
        }
        let id = note(m, "RaidId")?;
        self.state.raids.iter().find(|r| r.id == id)
    }
}

impl TenantRuntime {
    /// Points of interest around a place, with those who hold them.
    pub(crate) fn know_pois(&self, g: &mut TenantInner, dim: Dimension, at: BlockPos, radius: i32) {
        let new = g.world_for_mut(dim).index_pois(at, radius);
        if new.is_empty() {
            return;
        }
        let held: Vec<BlockPos> = super::brain::held_by_all(g, dim).filter(|p| new.contains(&ChunkPos::from_block(p.x, p.z))).collect();
        let w = g.world_for_mut(dim);
        held.into_iter().for_each(|p| {
            w.take_poi(p);
        });
    }

    pub(crate) fn is_village(&self, g: &mut TenantInner, dim: Dimension, at: BlockPos) -> bool {
        self.know_pois(g, dim, at, 32);
        g.world_for(dim).is_some_and(|w| w.is_village(at))
    }

    /// `BadOmenMobEffect` and `RaidOmenMobEffect`, before effects count down.
    pub(crate) fn tick_omens(&self, g: &mut TenantInner) {
        const OMENS: u64 = 1 << effect_id::BAD_OMEN | 1 << effect_id::RAID_OMEN;
        let ids: Vec<i32> =
            g.players.values().filter(|p| p.vitals.effects.mask & OMENS != 0 && p.gamemode != 3 && !p.vitals.is_dead).map(|p| p.entity_id).collect();
        for eid in ids {
            let p = &g.players[&eid];
            let (dim, at) = (p.dimension, BlockPos::new(p.x.floor() as i32, p.y.floor() as i32, p.z.floor() as i32));
            let find = |id: u8| p.vitals.effects.list.iter().find(|e| e.effect_id == id).copied();
            let (bad, due) = (find(effect_id::BAD_OMEN), find(effect_id::RAID_OMEN).filter(|e| e.duration_ticks == 1));
            if let Some(e) = bad.filter(|_| g.settings.difficulty > 0) {
                if self.is_village(g, dim, at) && g.raid_at(dim, at).is_none_or(|r| r.omen < 5) {
                    if let Some(p) = g.players.get_mut(&eid) {
                        p.vitals.effects.add(effect_id::RAID_OMEN, e.amplifier, 600);
                        p.vitals.effects.remove(effect_id::BAD_OMEN);
                        p.omen_at = Some(at);
                    }
                }
            }
            if let Some(e) = due {
                if let Some(pos) = g.players.get_mut(&eid).and_then(|p| p.omen_at.take()) {
                    self.begin_raid(g, eid, pos, e.amplifier);
                }
            }
        }
    }

    /// `Raids.createOrExtendRaid`
    fn begin_raid(&self, g: &mut TenantInner, eid: i32, pos: BlockPos, amplifier: u8) {
        let dim = g.players[&eid].dimension;
        if g.gamerules.get_bool(rule::DISABLE_RAIDS) || dim == Dimension::TheNether {
            return;
        }
        self.know_pois(g, dim, pos, 64);
        let Some(w) = g.world_for(dim) else { return };
        // PoiTypeTags.VILLAGE: beds, bells and workstations
        let l: Vec<BlockPos> = w.pois_near(pos, 64, Occupancy::Any, |k| k <= atomic_world::poi::MEETING).iter().filter(|p| p.used > 0).map(|p| p.pos).collect();
        let n = l.len() as f64;
        let mid = |f: fn(&BlockPos) -> i32| (l.iter().map(|p| f(p) as f64).sum::<f64>() * (1.0 / n)).floor() as i32;
        let center = if l.is_empty() { pos } else { BlockPos::new(mid(|p| p.x), mid(|p| p.y), mid(|p| p.z)) };
        let at = g.raid_at(dim, center).map(|r| r.id);
        let mut raid = match at.and_then(|id| g.state.raids.iter().position(|r| r.id == id)) {
            Some(i) => g.state.raids.remove(i),
            None => Raid {
                id: 0,
                dim: dim as u8,
                center: (center.x, center.y, center.z),
                started: false,
                active: true,
                ticks: 0,
                omen: 0,
                groups: 0,
                cooldown: 300,
                after: 0,
                total_health: 0.0,
                waves: waves(g.settings.difficulty),
                status: Status::Ongoing,
                heroes: Vec::new(),
                leaders: Vec::new(),
                spawn_at: None,
                astray: Vec::new(),
                celebrating: 0,
                bar: Bar::default(),
            },
        };
        if !raid.started || raid.status == Status::Ongoing && raid.omen < 5 {
            if raid.id == 0 {
                g.state.raid_ids += 1;
                raid.id = g.state.raid_ids;
            }
            // absorbRaidOmen
            raid.omen = (raid.omen + amplifier as i32 + 1).clamp(0, 5);
            if raid.groups == 0 {
                self.award_custom(g, eid, "raid_trigger", 1);
                self.criterion(g, eid, "voluntary_exile", &|_, _, _| true);
            }
        }
        if raid.id != 0 {
            g.state.raids.push(raid);
            g.state.raids.sort_by_key(|r| r.id);
        }
        g.survival_dirty = true;
    }

    /// `Raids.tick`
    pub(crate) fn tick_raids(&self, g: &mut TenantInner, interner: &SectionInterner) {
        if g.state.raids.is_empty() {
            return;
        }
        let comp = self.compression();
        for id in g.state.raids.iter().map(|r| r.id).collect::<Vec<_>>() {
            let Some(i) = g.state.raids.iter().position(|r| r.id == id) else { continue };
            // Out of the list while it is at it; whoever asks meanwhile asks about others.
            let mut raid = g.state.raids[i].clone();
            if g.gamerules.get_bool(rule::DISABLE_RAIDS) {
                raid.stop(g, comp);
            }
            if raid.status != Status::Stopped {
                self.tick_raid(g, &mut raid, interner);
            }
            let Some(i) = g.state.raids.iter().position(|r| r.id == id) else { continue };
            if raid.status == Status::Stopped {
                g.state.raids.remove(i);
                for m in g.mobs.iter_mut().filter(|m| note(m, "RaidId") == Some(id)) {
                    forget(m, "RaidId");
                }
            } else {
                raid.heroes = std::mem::take(&mut g.state.raids[i].heroes);
                g.state.raids[i] = raid;
            }
            g.survival_dirty = true;
        }
    }

    fn tick_raid(&self, g: &mut TenantInner, raid: &mut Raid, interner: &SectionInterner) {
        let comp = self.compression();
        let dim = raid.dim();
        if raid.over() {
            raid.celebrating += 1;
            if raid.celebrating >= 600 {
                return raid.stop(g, comp);
            }
            if raid.celebrating % 20 == 0 {
                self.raid_players(g, raid);
                raid.bar.set_visible(g, true, comp);
                if raid.status == Status::Victory {
                    raid.bar.set_progress(g, 0.0, comp);
                    raid.bar.set_name(g, Text::tr("event.minecraft.raid.victory.full", vec![]), comp);
                } else {
                    raid.bar.set_name(g, Text::tr("event.minecraft.raid.defeat.full", vec![]), comp);
                }
            }
            return;
        }
        let was = raid.active;
        raid.active = close(g, dim, raid.center(), g.settings.view_distance.clamp(2, 32) + 1);
        if g.settings.difficulty == 0 {
            return raid.stop(g, comp);
        }
        if was != raid.active {
            raid.bar.set_visible(g, raid.active, comp);
        }
        if !raid.active {
            return;
        }
        if !self.is_village(g, dim, raid.center()) {
            // moveRaidCenterToNearbyVillageSection
            let c = raid.center();
            let w = g.world_for(dim).expect("a world with a raid");
            let sections = (-2..=2).flat_map(|x| (-2..=2).flat_map(move |y| (-2..=2).map(move |z| (x, y, z))));
            let mid = |v: i32, d: i32| ((v >> 4) + d) * 16 + 8;
            let near = sections.map(|(x, y, z)| BlockPos::new(mid(c.x, x), mid(c.y, y), mid(c.z, z))).filter(|p| w.is_village(*p));
            if let Some(p) = near.min_by(|a, b| dist2(*a, c).total_cmp(&dist2(*b, c))) {
                raid.center = (p.x, p.y, p.z);
            } else if raid.groups > 0 {
                raid.status = Status::Loss;
            } else {
                raid.stop(g, comp);
            }
        }
        raid.ticks += 1;
        if raid.ticks >= 48000 {
            return raid.stop(g, comp);
        }
        let alive = raiders(g, raid.id);
        let mut r = Rng(g.world_for_mut(dim).rand_u64());
        if alive == 0 && raid.more_waves() {
            if raid.cooldown <= 0 {
                if raid.cooldown == 0 && raid.groups > 0 {
                    raid.cooldown = 300;
                    raid.bar.set_name(g, raid_name(), comp);
                    return;
                }
            } else {
                let lost = raid.spawn_at.is_some_and(|p| !close(g, dim, p, g.settings.view_distance.clamp(2, 10)));
                if raid.spawn_at.is_none() && raid.cooldown % 5 == 0 || lost {
                    raid.spawn_at = self.raid_spawn(g, raid, 8, &mut r);
                }
                if raid.cooldown == 300 || raid.cooldown % 20 == 0 {
                    self.raid_players(g, raid);
                }
                raid.cooldown -= 1;
                raid.bar.set_progress(g, ((300 - raid.cooldown) as f32 / 300.0).clamp(0.0, 1.0), comp);
            }
        }
        if raid.ticks % 20 == 0 {
            self.raid_players(g, raid);
            self.raid_strays(g, raid);
            let name = match alive {
                1 | 2 => {
                    let left = Text::tr("event.minecraft.raid.raiders_remaining", vec![Text::Int(alive)]);
                    raid_name().append(vec![Text::lit(" - "), left])
                }
                _ => raid_name(),
            };
            raid.bar.set_name(g, name, comp);
        }
        let (mut horn, mut tries) = (false, 0);
        loop {
            let bonus = raid.groups == raid.waves && raid.omen > 1;
            if raid.cooldown != 0 || raid.groups >= raid.waves && !bonus || raiders(g, raid.id) != 0 {
                break;
            }
            match raid.spawn_at.or_else(|| self.raid_spawn(g, raid, 20, &mut r)) {
                Some(p) => {
                    raid.started = true;
                    self.raid_group(g, raid, p, bonus, &mut r, interner);
                    if !std::mem::replace(&mut horn, true) {
                        self.raid_horn(g, raid, p, r.next() as i64);
                    }
                }
                None => tries += 1,
            }
            if tries > 5 {
                raid.stop(g, comp);
                break;
            }
        }
        if raid.started && !raid.more_waves() && alive == 0 {
            if raid.after < 40 {
                raid.after += 1;
                return;
            }
            raid.status = Status::Victory;
            let heroes: Vec<Uuid> = g.state.raids.iter().find(|o| o.id == raid.id).map(|o| o.heroes.clone()).unwrap_or_default();
            let ids: Vec<i32> = g.players.values().filter(|p| heroes.contains(&p.uuid) && p.gamemode != 3).map(|p| p.entity_id).collect();
            for eid in ids {
                if let Some(p) = g.players.get_mut(&eid) {
                    let e = ActiveEffect {
                        effect_id: effect_id::HERO_OF_THE_VILLAGE,
                        amplifier: (raid.omen - 1).max(0) as u8,
                        duration_ticks: 48000,
                        flags: effect_flag::ICON,
                    };
                    p.vitals.effects.add_effect(e);
                }
                self.award_custom(g, eid, "raid_win", 1);
                self.criterion(g, eid, "hero_of_the_village", &|_, _, _| true);
            }
        }
    }

    /// `updatePlayers`: who sees the bar.
    fn raid_players(&self, g: &TenantInner, raid: &mut Raid) {
        let dim = raid.dim();
        let here = |p: &&crate::tenant::ConnectedPlayer| {
            let at = BlockPos::new(p.x.floor() as i32, p.y.floor() as i32, p.z.floor() as i32);
            let mine = dist2(raid.center(), at);
            p.dimension == dim
                && !p.vitals.is_dead
                && raid.active
                && mine < 9216.0
                && g.raid_at(dim, at).is_none_or(|o| o.id == raid.id || dist2(o.center(), at) >= mine)
        };
        let now = g.players.values().filter(here).map(|p| p.entity_id).collect();
        raid.bar.set_players(g, now, self.compression());
    }

    /// `updateRaiders`: those too far away do not count any longer.
    fn raid_strays(&self, g: &mut TenantInner, raid: &mut Raid) {
        let dim = raid.dim();
        let mut gone = Vec::new();
        for i in 0..g.mobs.len() {
            let m = &g.mobs[i];
            if note(m, "RaidId") != Some(raid.id) {
                continue;
            }
            let (id, at) = (m.entity_id, block_of(m));
            if m.dimension != dim || dist2(raid.center(), at) >= 12544.0 {
                gone.push(id);
            } else if m.ai.as_ref().is_some_and(|a| a.tick_count > 600) {
                let village = g.world_for(dim).is_some_and(|w| w.is_village(at));
                let k = raid.astray.iter().position(|s| s.0 == id);
                if !village && g.mobs[i].no_action > 2400 {
                    match k {
                        Some(k) => raid.astray[k].1 += 1,
                        None => raid.astray.push((id, 1)),
                    }
                }
                if raid.astray.iter().any(|s| s.0 == id && s.1 >= 30) {
                    gone.push(id);
                }
            }
        }
        for id in gone {
            let Some(m) = g.mobs.iter_mut().find(|m| m.entity_id == id) else { continue };
            raid.total_health -= m.health;
            forget(m, "RaidId");
            let wave = note(m, "Wave").unwrap_or(0);
            if note(m, "PatrolLeader").unwrap_or(0) != 0 {
                raid.leaders.retain(|l| l.0 != wave);
            }
            raid.astray.retain(|s| s.0 != id);
            raid.update_bar(g, self.compression());
        }
    }

    /// `findRandomSpawnPos`
    fn raid_spawn(&self, g: &mut TenantInner, raid: &Raid, tries: i32, r: &mut Rng) -> Option<BlockPos> {
        let dim = raid.dim();
        let i = raid.cooldown / 20;
        let f = 0.22f32 * i as f32 - 0.24;
        let start = r.f32() * std::f32::consts::TAU;
        let ravager = atomic_data::entity_id_by_name("ravager")?;
        for k in 0..tries {
            let a = start + std::f32::consts::PI * k as f32 / 8.0;
            let far = |v: f32| (v * 32.0 * f).floor() as i32;
            let step = f.floor() as i32;
            let x = raid.center.0 + far(cos(a)) + r.int(3) * step;
            let z = raid.center.2 + far(sin(a)) + r.int(3) * step;
            let w = g.world_for(dim)?;
            if !w.is_ready(ChunkPos::from_block(x, z)) {
                continue;
            }
            let p = BlockPos::new(x, w.height(HeightmapKind::WorldSurface, x, z), z);
            if (p.y - raid.center.1).abs() > 96 || i > 7 && self.is_village(g, dim, p) {
                continue;
            }
            let w = g.world_for(dim)?;
            let known = [-10, 10].iter().all(|dx| [-10, 10].iter().all(|dz| w.is_ready(ChunkPos::from_block(x + dx, z + dz))));
            let below = atomic_data::block_def_for_state(w.get_block(rel(p, Dir::Down))).name;
            let fits = placement_ok(w, ravager, p) || below == "snow" && blocks::is_air(w.get_block(p));
            if known && fits && close(g, dim, p, g.settings.view_distance.clamp(2, 10)) {
                return Some(p);
            }
        }
        None
    }

    /// `spawnGroup`
    fn raid_group(&self, g: &mut TenantInner, raid: &mut Raid, p: BlockPos, bonus: bool, r: &mut Rng, interner: &SectionInterner) {
        let wave = raid.groups + 1;
        raid.total_health = 0.0;
        let dif = g.settings.difficulty;
        let mut led = false;
        for (kind, counts) in RAIDERS {
            let more = match kind {
                "vindicator" | "pillager" => match dif {
                    1 => r.int(2),
                    2 => 1,
                    _ => 2,
                },
                "witch" if dif != 1 && wave > 2 && wave != 4 => 1,
                "ravager" => (dif != 1 && bonus) as i32,
                _ => 0,
            };
            let more = if more > 0 { r.int(more + 1) } else { 0 };
            let n = counts[if bonus { raid.waves } else { wave } as usize & 7] + more;
            for k in 0..n {
                let leads = !led && !matches!(kind, "ravager" | "witch");
                let Some(id) = self.raid_member(g, raid, wave, kind, p, leads, r) else { break };
                led |= leads;
                if kind == "ravager" {
                    let rider = if wave == waves(2) {
                        "pillager"
                    } else if wave >= waves(3) {
                        if k == 0 { "evoker" } else { "vindicator" }
                    } else {
                        continue;
                    };
                    if let Some(o) = self.raid_member(g, raid, wave, rider, p, false, r) {
                        self.start_riding(g, o, id, true);
                    }
                }
            }
        }
        let _ = interner;
        raid.spawn_at = None;
        raid.groups += 1;
        raid.update_bar(g, self.compression());
    }

    /// `joinRaid` of somebody new.
    #[allow(clippy::too_many_arguments)]
    fn raid_member(&self, g: &mut TenantInner, raid: &mut Raid, wave: i32, kind: &str, p: BlockPos, leads: bool, r: &mut Rng) -> Option<i32> {
        let dim = raid.dim();
        let t = atomic_data::entity_id_by_name(kind)?;
        let at = [p.x as f64 + 0.5, p.y as f64 + 1.0, p.z as f64 + 0.5];
        let mut m = WorldMob::new(self.alloc_entity_id(), Uuid::new_v4(), t, dim, at[0], at[1], at[2]);
        let id = m.entity_id;
        raid.total_health += m.max_health();
        if leads {
            wear_banner(&mut m);
            set_note(&mut m, "PatrolLeader", Tag::Byte(1));
            set_note(&mut m, "Patrolling", Tag::Byte(1));
            raid.leaders.retain(|l| l.0 != wave);
            raid.leaders.push((wave, id));
        }
        let b = g.birth_at(dim, at, Reason::Event);
        be_born(&mut m, &b, &mut Group::default(), r);
        set_note(&mut m, "CanJoinRaid", Tag::Byte(1));
        set_note(&mut m, "Wave", Tag::Int(wave));
        set_note(&mut m, "RaidId", Tag::Int(raid.id));
        // applyRaidBuffs
        let ench = |name: &str, level: u8, item: &str| {
            let mut s = ItemStack::new(atomic_data::item_id_by_name(item).unwrap_or(0) as i32, 1);
            if level > 0 {
                s.set_enchant(loot::enchant_id(name), level);
            }
            s
        };
        match kind {
            "pillager" if r.f32() <= raid.odds() && raid.odds() > 0.0 && wave > waves(1) => {
                m.equipment_mut()[0] = ench("quick_charge", if wave > waves(2) { 2 } else { 1 }, "crossbow");
            }
            "vindicator" => {
                let lucky = r.f32() <= raid.odds() && raid.odds() > 0.0;
                let level = if !lucky { 0 } else if wave > waves(2) { 2 } else { 1 };
                m.equipment_mut()[0] = ench("sharpness", level, "iron_axe");
            }
            _ => {}
        }
        Some(self.add_mob(g, m))
    }

    /// `playSound`: everybody hears the horn from where the wave is.
    fn raid_horn(&self, g: &TenantInner, raid: &Raid, p: BlockPos, seed: i64) {
        let Some(horn) = atomic_data::sound_event_id("event.raid.horn") else { return };
        let to = (p.x as f64 + 0.5, p.z as f64 + 0.5);
        for o in g.players.values().filter(|o| o.dimension == raid.dim()) {
            let (dx, dz) = (to.0 - o.x, to.1 - o.z);
            let d = (dx * dx + dz * dz).sqrt();
            if d <= 64.0 || raid.bar.players.contains(&o.entity_id) {
                let at = (o.x + 13.0 / d * dx, o.y, o.z + 13.0 / d * dz);
                let _ = o.tx.try_send(atomic_protocol::packets::encode_sound(horn, 6, at, 64.0, 1.0, seed, self.compression()));
            }
        }
    }

    /// `Raider.aiStep`: whoever is near a raid joins in.
    pub(super) fn raider_joins(&self, g: &mut TenantInner, i: usize) {
        let m = &g.mobs[i];
        if g.state.raids.is_empty() || note(m, "CanJoinRaid").unwrap_or(0) == 0 || m.no_action > 2400 || g.raid_of(m).is_some() {
            return;
        }
        let Some((id, wave)) = g.raid_at(m.dimension, block_of(m)).map(|r| (r.id, r.groups)) else { return };
        self.recruit(g, i, id, wave);
    }

    /// `joinRaid` of somebody who was there already.
    pub(super) fn recruit(&self, g: &mut TenantInner, i: usize, id: i32, wave: i32) {
        let m = &mut g.mobs[i];
        set_note(m, "RaidId", Tag::Int(id));
        set_note(m, "Wave", Tag::Int(wave));
        set_note(m, "CanJoinRaid", Tag::Byte(1));
        let health = m.health;
        let Some(k) = g.state.raids.iter().position(|r| r.id == id) else { return };
        let mut raid = g.state.raids[k].clone();
        raid.total_health += health;
        raid.update_bar(g, self.compression());
        g.state.raids[k] = raid;
    }

    /// `Raid.updateBossbar`
    pub(super) fn raid_bar(&self, g: &mut TenantInner, m: usize) {
        if g.state.raids.is_empty() {
            return;
        }
        let Some(k) = note(&g.mobs[m], "RaidId").and_then(|id| g.state.raids.iter().position(|r| r.id == id)) else { return };
        let mut raid = g.state.raids[k].clone();
        raid.update_bar(g, self.compression());
        g.state.raids[k] = raid;
    }

    /// `Raider.die`; the dead one is no longer among the mobs.
    pub(super) fn raider_died(&self, g: &mut TenantInner, dead: &WorldMob, by: Option<i32>) {
        if g.state.raids.is_empty() {
            return;
        }
        let Some(k) = note(dead, "RaidId").and_then(|id| g.state.raids.iter().position(|r| r.id == id)) else { return };
        let hero = by.and_then(|b| g.players.get(&b)).map(|p| p.uuid);
        let mut raid = g.state.raids[k].clone();
        if note(dead, "PatrolLeader").unwrap_or(0) != 0 {
            let wave = note(dead, "Wave").unwrap_or(0);
            raid.leaders.retain(|l| l.0 != wave);
        }
        if let Some(u) = hero.filter(|u| !raid.heroes.contains(u)) {
            raid.heroes.push(u);
        }
        raid.update_bar(g, self.compression());
        g.state.raids[k] = raid;
    }
}

/// `setLeader`
pub fn wear_banner(m: &mut WorldMob) {
    m.equipment_mut()[5] = crate::vanilla::cmd_items::ominous_banner();
    super::birth::chance(m, 5, 2.0);
}

fn raiders(g: &TenantInner, id: i32) -> i32 {
    g.mobs.iter().filter(|m| m.health > 0.0 && note(m, "RaidId") == Some(id)).count() as i32
}

/// Whether somebody keeps the chunk of a place going.
pub(super) fn close(g: &TenantInner, dim: Dimension, p: BlockPos, chunks: i32) -> bool {
    let c = ChunkPos::from_block(p.x, p.z);
    g.players.values().filter(|o| o.dimension == dim).any(|o| {
        let q = ChunkPos::from_block(o.x.floor() as i32, o.z.floor() as i32);
        (q.x - c.x).abs().max((q.z - c.z).abs()) <= chunks
    })
}

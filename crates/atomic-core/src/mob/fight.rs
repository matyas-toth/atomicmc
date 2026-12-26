//! The fight for the End (`EndDragonFight`, `DragonRespawnAnimation`): its bar, the fountain, the
//! crystals on their towers, gateways and the return of the dragon. An End nobody is in does
//! nothing at all.

use super::dragon::{is_dragon, set_phase, HOLDING};
use super::raids::Bar;
use crate::mob_ai::WorldMob;
use crate::tenant::{TenantInner, TenantRuntime};
use crate::vanilla::blast::{Blast, Interaction};
use crate::vanilla::nbt::Tag;
use atomic_protocol::text::Text;
use atomic_protocol::types::BlockPos;
use atomic_world::live::{dragon_work, DragonWork};
use atomic_world::physics::Aabb;
use atomic_world::section::SectionInterner;
use atomic_world::vredstone::{rel, Dir};
use atomic_world::worldgen::feature::end::{end_spikes, EndSpike};
use atomic_world::worldgen::level::{shuffle, HeightmapKind};
use atomic_world::worldgen::random::LegacyRandom;
use atomic_world::{blocks, ChunkPos, Dimension};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

const END: Dimension = Dimension::TheEnd;
const SKY: BlockPos = BlockPos { x: 0, y: 128, z: 0 };

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stage {
    Start,
    Preparing,
    Pillars,
    Dragon,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Fight {
    needs_scan: bool,
    killed: bool,
    pub previously_killed: bool,
    pub dragon: Option<Uuid>,
    portal: Option<(i32, i32, i32)>,
    /// Gateways still to come, the next one last.
    gateways: Vec<i32>,
    #[serde(skip)]
    pub crystals_alive: i32,
    /// Ticks since the dragon was seen, crystals were counted and players were looked for.
    #[serde(skip)]
    since: [i32; 3],
    #[serde(skip)]
    stage: Option<(Stage, i32)>,
    #[serde(skip)]
    crystals: Vec<i32>,
    #[serde(skip, default = "bar")]
    bar: Bar,
}

fn bar() -> Bar {
    Bar::of_dragon()
}

impl Fight {
    fn new(seed: i64) -> Self {
        let mut gateways: Vec<i32> = (0..20).collect();
        shuffle(&mut gateways, &mut LegacyRandom::new(seed));
        Fight {
            needs_scan: true,
            killed: false,
            previously_killed: false,
            dragon: None,
            portal: None,
            gateways,
            crystals_alive: 0,
            since: [0, 0, 20],
            stage: None,
            crystals: Vec::new(),
            bar: bar(),
        }
    }

    fn portal(&self) -> Option<BlockPos> {
        self.portal.map(|p| BlockPos::new(p.0, p.1, p.2))
    }
}

fn named(st: u16, n: &str) -> bool {
    atomic_data::block_def_for_state(st).name == n
}

/// Whether the fountain stands around this bedrock column.
fn is_fountain(g: &mut TenantInner, c: BlockPos) -> bool {
    let w = g.world_for_mut(END);
    let rock = |x: i32, y: i32, z: i32| named(w.get_block(BlockPos::new(c.x + x, c.y + y, c.z + z)), "bedrock");
    (0..4).all(|y| rock(0, y, 0))
        && (-3i32..=3).all(|x| {
            (-3i32..=3).all(|z| {
                let (a, b) = (x.abs().max(z.abs()), x.abs().min(z.abs()));
                let rim = a == 3 && b <= 1 || a == 2 && b == 2;
                let floor = a <= 1 || a == 2 && b <= 1;
                (!rim || rock(x, 0, z)) && (!floor || rock(x, -1, z))
            })
        })
}

/// End portals that lie open near the middle.
fn open_portals(g: &mut TenantInner) -> Vec<BlockPos> {
    let mut out = Vec::new();
    let w = g.world_for_mut(END);
    let min = END.min_y();
    for x in -8..=8 {
        for z in -8..=8 {
            let c = ChunkPos { x, z };
            if !w.is_ready(c) {
                continue;
            }
            for (i, s) in w.sections(c).iter().enumerate() {
                if !s.any_state(|st| st == blocks::END_PORTAL) {
                    continue;
                }
                for k in (0..4096usize).filter(|k| s.get(k & 15, k >> 8, k >> 4 & 15) == blocks::END_PORTAL) {
                    out.push(BlockPos::new(x * 16 + (k & 15) as i32, min + (i * 16 + (k >> 8)) as i32, z * 16 + (k >> 4 & 15) as i32));
                }
            }
        }
    }
    out
}

fn spikes(g: &mut TenantInner) -> Vec<EndSpike> {
    end_spikes(g.world_for_mut(END).seed as i64)
}

/// `getTopBoundingBox` and who is in it
fn on_spike(g: &TenantInner, s: &EndSpike) -> Vec<i32> {
    let (x, z, r) = (s.x as f64, s.z as f64, s.radius as f64);
    let b = Aabb { min: [x - r, -2032.0, z - r], max: [x + r, 2031.0, z + r] };
    crystals_in(g, &b)
}

fn crystals_in(g: &TenantInner, b: &Aabb) -> Vec<i32> {
    let l = g.generic_entities.iter().filter(|e| e.dimension == END && e.kind() == "end_crystal" && Aabb::of_entity(e.x, e.y, e.z, 2.0, 2.0).intersects(b));
    l.map(|e| e.entity_id).collect()
}

/// `setBeamTarget`
fn beam(g: &mut TenantInner, ids: &[i32], to: Option<BlockPos>) {
    for e in g.generic_entities.iter_mut().filter(|e| ids.contains(&e.entity_id)) {
        match to {
            Some(p) => {
                e.nbt_mut().put("beam_target", Tag::IntArray(vec![p.x, p.y, p.z]));
            }
            None => {
                e.nbt_mut().remove("beam_target");
            }
        }
    }
}

fn near_enough(p: &crate::tenant::ConnectedPlayer) -> bool {
    p.dimension == END && !p.vitals.is_dead && p.x * p.x + (p.y - 128.0).powi(2) + p.z * p.z <= 192.0 * 192.0
}

impl TenantRuntime {
    fn with_fight<R>(&self, g: &mut TenantInner, f: impl FnOnce(&Self, &mut TenantInner, &mut Fight) -> R) -> Option<R> {
        let mut fight = g.state.fight.take()?;
        let r = f(self, g, &mut fight);
        g.state.fight = Some(fight);
        Some(r)
    }

    /// `EndDragonFight.tick`
    pub(crate) fn tick_fight(&self, g: &mut TenantInner, interner: &SectionInterner) {
        if g.state.fight.is_none() {
            if !g.players.values().any(near_enough) {
                return;
            }
            let seed = g.world_for_mut(END).seed as i64;
            g.state.fight = Some(Box::new(Fight::new(seed)));
        }
        // The dragon asks the fight how many crystals there are, so it stays where it is.
        let mut f = g.state.fight.as_mut().map(|f| (**f).clone()).unwrap_or_else(|| Fight::new(0));
        let comp = self.compression();
        f.bar.set_visible(g, !f.killed, comp);
        f.since[2] += 1;
        if f.since[2] >= 20 {
            let now: Vec<i32> = g.players.values().filter(|p| near_enough(p)).map(|p| p.entity_id).collect();
            f.bar.set_players(g, now, comp);
            f.since[2] = 0;
        }
        if f.bar.players.is_empty() {
            g.state.fight = Some(Box::new(f));
            return;
        }
        let loaded = (-8..=8).all(|x| g.world_for_mut(END).awake((x * 16) as f64, 128.0));
        if f.needs_scan && loaded {
            self.scan_end(g, &mut f, interner);
            f.needs_scan = false;
        }
        if let Some((stage, time)) = f.stage {
            f.stage = Some((stage, time + 1));
            self.returns(g, &mut f, stage, time, interner);
        }
        if !f.killed {
            f.since[0] += (f.dragon.is_some()) as i32;
            if (f.dragon.is_none() || f.since[0] >= 1200) && loaded {
                match g.mobs.iter().find(|m| m.dimension == END && is_dragon(m)) {
                    Some(m) => f.dragon = Some(m.uuid),
                    None => {
                        self.new_dragon(g, &mut f);
                    }
                }
                f.since[0] = 0;
            }
            f.since[1] += 1;
            if f.since[1] >= 100 && loaded {
                self.count_crystals(g, &mut f);
            }
        }
        g.state.fight = Some(Box::new(f));
    }

    /// `scanState`
    fn scan_end(&self, g: &mut TenantInner, f: &mut Fight, interner: &SectionInterner) {
        f.previously_killed = !open_portals(g).is_empty();
        if !f.previously_killed && self.find_fountain(g, f).is_none() {
            self.fountain(g, f, false, interner);
        }
        f.dragon = g.mobs.iter().find(|m| m.dimension == END && is_dragon(m)).map(|m| m.uuid);
        f.killed = f.dragon.is_none() && f.previously_killed;
    }

    /// `findExitPortal`
    fn find_fountain(&self, g: &mut TenantInner, f: &mut Fight) -> Option<BlockPos> {
        let mut seen = Vec::new();
        for p in open_portals(g) {
            for x in -2..=2 {
                for z in -2..=2 {
                    let c = BlockPos::new(p.x + x, p.y, p.z + z);
                    if !seen.contains(&c) {
                        seen.push(c);
                    }
                }
            }
        }
        let top = g.world_for_mut(END).height(HeightmapKind::MotionBlocking, 0, 0);
        seen.extend((END.min_y()..=top).rev().map(|y| BlockPos::new(0, y, 0)));
        let c = seen.into_iter().find(|c| is_fountain(g, *c))?;
        f.portal.get_or_insert((c.x, c.y, c.z));
        Some(c)
    }

    /// `spawnExitPortal`
    fn fountain(&self, g: &mut TenantInner, f: &mut Fight, active: bool, interner: &SectionInterner) {
        let low = END.min_y() + 1;
        let p = f.portal().unwrap_or_else(|| {
            let w = g.world_for_mut(END);
            let mut y = w.height(HeightmapKind::MotionBlockingNoLeaves, 0, 0) - 1;
            while y > 63 && named(w.get_block(BlockPos::new(0, y, 0)), "bedrock") {
                y -= 1;
            }
            BlockPos::new(0, y, 0)
        });
        let p = BlockPos::new(p.x, p.y.max(low), p.z);
        f.portal = Some((p.x, p.y, p.z));
        self.end_work(g, DragonWork::Fountain { at: p, active }, interner);
    }

    fn end_work(&self, g: &mut TenantInner, w: DragonWork, interner: &SectionInterner) {
        let extra = self.world_act(g, END, interner, |world, cx| dragon_work(world, cx, w));
        self.adopt_placed(g, END, extra);
    }

    /// `createNewDragon`
    fn new_dragon(&self, g: &mut TenantInner, f: &mut Fight) -> Option<i32> {
        let kind = atomic_data::entity_id_by_name("ender_dragon")?;
        let yaw = g.world_for_mut(END).rand_f32() * 360.0;
        let mut m = WorldMob::new(self.alloc_entity_id(), Uuid::new_v4(), kind, END, 0.0, 128.0, 0.0);
        m.yaw = super::wrap_degrees(yaw);
        m.keep_mut().dragon = Some(Default::default());
        f.dragon = Some(m.uuid);
        let id = self.add_mob(g, m);
        if let Some(i) = g.mobs.iter().position(|m| m.entity_id == id) {
            set_phase(self, g, i, HOLDING);
        }
        self.calm_crystals(g);
        Some(id)
    }

    /// `resetSpikeCrystals`
    fn calm_crystals(&self, g: &mut TenantInner) {
        for s in spikes(g) {
            let l = on_spike(g, &s);
            beam(g, &l, None);
            for e in g.generic_entities.iter_mut().filter(|e| l.contains(&e.entity_id)) {
                e.nbt_mut().put("Invulnerable", Tag::Byte(0));
            }
        }
    }

    /// `updateCrystalCount`
    fn count_crystals(&self, g: &mut TenantInner, f: &mut Fight) {
        f.since[1] = 0;
        f.crystals_alive = spikes(g).iter().map(|s| on_spike(g, s).len() as i32).sum();
    }

    /// `DragonRespawnAnimation.tick`
    fn returns(&self, g: &mut TenantInner, f: &mut Fight, stage: Stage, time: i32, interner: &SectionInterner) {
        let comp = self.compression();
        match stage {
            Stage::Start => {
                beam(g, &f.crystals, Some(SKY));
                f.stage = Some((Stage::Preparing, 0));
            }
            Stage::Preparing => {
                if time >= 100 {
                    f.stage = Some((Stage::Pillars, 0));
                } else if matches!(time, 0 | 50..=52 | 95..) {
                    g.level_event(END, 3001, SKY, 0, false, comp);
                }
            }
            Stage::Pillars => {
                let (first, last) = (time % 40 == 0, time % 40 == 39);
                if !first && !last {
                    return;
                }
                let l = spikes(g);
                match l.get((time / 40) as usize).copied() {
                    Some(s) if first => beam(g, &f.crystals, Some(BlockPos::new(s.x, s.height + 1, s.z))),
                    Some(s) => {
                        for y in -10..=10 {
                            for z in -10..=10 {
                                for x in -10..=10 {
                                    let p = BlockPos::new(s.x + x, s.height + y, s.z + z);
                                    let st = g.world_for_mut(END).get_block(p);
                                    if !blocks::is_air(st) {
                                        self.set_state(g, END, interner, p, blocks::AIR, 3);
                                    }
                                }
                            }
                        }
                        let at = (s.x as f64 + 0.5, s.height as f64, s.z as f64 + 0.5);
                        g.state.fight = Some(Box::new(f.clone()));
                        self.explode(g, END, at, Blast::new(5.0, Interaction::Block), interner);
                        self.end_work(g, DragonWork::Tower(s), interner);
                        let new = on_spike(g, &s);
                        beam(g, &new, Some(SKY));
                    }
                    None if first => f.stage = Some((Stage::Dragon, 0)),
                    None => {}
                }
            }
            Stage::Dragon => {
                if time >= 100 {
                    f.stage = None;
                    f.killed = false;
                    if let Some(id) = self.new_dragon(g, f) {
                        if let Some(e) = g.subject(id) {
                            for p in f.bar.players.clone() {
                                self.criterion(g, p, "summoned_entity", &|g, w, me| crate::vanilla::advancements::about(g, &w["entity"], &e, me.pos));
                            }
                        }
                    }
                    self.calm_crystals(g);
                    let old = std::mem::take(&mut f.crystals);
                    g.state.fight = Some(Box::new(f.clone()));
                    for id in old {
                        beam(g, &[id], None);
                        let Some(at) = g.generic_entities.iter().find(|e| e.entity_id == id).map(|e| (e.x, e.y, e.z)) else { continue };
                        let b = Blast { source: Some(id), ..Blast::new(6.0, Interaction::None) };
                        self.explode(g, END, at, b, interner);
                        g.generic_entities.retain(|e| e.entity_id != id);
                    }
                } else if time >= 80 || (1..5).contains(&time) {
                    g.level_event(END, 3001, SKY, 0, false, comp);
                } else if time == 0 {
                    beam(g, &f.crystals, Some(SKY));
                }
            }
        }
    }

    /// `tryRespawn`: four crystals on the rim of the fountain bring the dragon back.
    pub(crate) fn crystal_placed(&self, g: &mut TenantInner, dim: Dimension, at: BlockPos) {
        if dim != END {
            return;
        }
        let interner = self.interner.clone();
        self.with_fight(g, |rt, g, f| {
            if !f.killed || f.stage.is_some() {
                return;
            }
            if f.portal.is_none() && rt.find_fountain(g, f).is_none() {
                rt.fountain(g, f, true, &interner);
            }
            let Some(p) = f.portal() else { return };
            let (dx, dy, dz) = ((at.x - p.x).abs(), at.y - p.y, (at.z - p.z).abs());
            if !(0..=1).contains(&dy) || !(dx <= 1 && dz <= 3 || dx <= 3 && dz <= 1) {
                return;
            }
            let up = BlockPos::new(p.x, p.y + 1, p.z);
            let mut all = Vec::new();
            for d in Dir::HORIZONTAL {
                let q = rel(rel(up, d), d);
                let b = Aabb { min: [q.x as f64, q.y as f64, q.z as f64], max: [q.x as f64 + 1.0, q.y as f64 + 1.0, q.z as f64 + 1.0] };
                let l = crystals_in(g, &b);
                if l.is_empty() {
                    return;
                }
                all.extend(l);
            }
            // respawnDragon
            while let Some(c) = rt.find_fountain(g, f) {
                for y in -1..4 {
                    for z in -3..=3 {
                        for x in -3..=3 {
                            let q = BlockPos::new(c.x + x, c.y + y, c.z + z);
                            let st = g.world_for_mut(END).get_block(q);
                            if named(st, "bedrock") || st == blocks::END_PORTAL {
                                let stone = atomic_data::default_state_by_name("end_stone").unwrap_or(1);
                                rt.set_state(g, END, &interner, q, stone, 3);
                            }
                        }
                    }
                }
            }
            f.stage = Some((Stage::Start, 0));
            f.crystals = all;
            rt.fountain(g, f, false, &interner);
        });
    }

    /// `onCrystalDestroyed`
    pub(crate) fn crystal_gone(&self, g: &mut TenantInner, dim: Dimension, id: i32, at: [f64; 3], by: Option<i32>) {
        if dim != END {
            return;
        }
        let interner = self.interner.clone();
        let whose = self.with_fight(g, |rt, g, f| {
            if f.stage.is_some() && f.crystals.contains(&id) {
                f.stage = None;
                f.crystals.clear();
                rt.calm_crystals(g);
                rt.fountain(g, f, true, &interner);
                return None;
            }
            rt.count_crystals(g, f);
            f.dragon
        });
        let Some(u) = whose.flatten() else { return };
        if let Some(i) = g.mobs.iter().position(|m| m.uuid == u && m.health > 0.0) {
            self.dragon_loses_crystal(g, i, id, at, by);
        }
    }

    /// `updateDragon`
    pub(crate) fn fight_sees(&self, g: &mut TenantInner, i: usize) {
        let m = &g.mobs[i];
        if m.dimension != END || g.state.fight.as_ref().is_none_or(|f| f.dragon != Some(m.uuid)) {
            return;
        }
        let left = m.health / super::living::max_health(m);
        let title = if m.custom_name().is_some() { g.entity_view(m.entity_id).map(|v| v.display_name()) } else { None };
        let comp = self.compression();
        self.with_fight(g, |_, g, f| {
            f.bar.set_progress(g, left, comp);
            f.bar.set_name(g, title.unwrap_or_else(|| Text::tr("entity.minecraft.ender_dragon", vec![])), comp);
            f.since[0] = 0;
        });
    }

    /// `setDragonKilled`: the way out opens, and another gateway.
    pub(crate) fn dragon_killed(&self, g: &mut TenantInner, m: &WorldMob) {
        if m.dimension != END || g.state.fight.as_ref().is_none_or(|f| f.dragon != Some(m.uuid)) {
            return;
        }
        let interner = self.interner.clone();
        self.with_fight(g, |rt, g, f| {
            let comp = rt.compression();
            f.bar.set_progress(g, 0.0, comp);
            f.bar.set_visible(g, false, comp);
            rt.fountain(g, f, true, &interner);
            if let Some(i) = f.gateways.pop() {
                let a = 2.0 * (-std::f64::consts::PI + std::f64::consts::PI / 20.0 * i as f64);
                let p = BlockPos::new((96.0 * a.cos()).floor() as i32, 75, (96.0 * a.sin()).floor() as i32);
                g.level_event(END, 3000, p, 0, false, comp);
                rt.end_work(g, DragonWork::Gateway(p), &interner);
            }
            if !f.previously_killed {
                let y = g.world_for_mut(END).height(HeightmapKind::MotionBlocking, 0, 0);
                if let Some(egg) = atomic_data::default_state_by_name("dragon_egg") {
                    rt.set_state(g, END, &interner, BlockPos::new(0, y, 0), egg, 3);
                }
            }
            f.previously_killed = true;
            f.killed = true;
        });
    }

    /// `EndCrystal.tick`: fire always burns under it in the End.
    pub(crate) fn tick_crystal(&self, g: &mut TenantInner, i: usize, interner: &SectionInterner) -> bool {
        let e = &g.generic_entities[i];
        if e.dimension != END {
            return true;
        }
        let p = BlockPos::new(e.x.floor() as i32, e.y.floor() as i32, e.z.floor() as i32);
        let Some(w) = g.world_for(END).filter(|w| w.is_ready(ChunkPos::from_block(p.x, p.z))) else { return true };
        if blocks::is_air(w.get_block(p)) {
            let fire = atomic_world::behavior::fire_state(w, p);
            self.set_state(g, END, interner, p, fire, 3);
        }
        true
    }

    /// Ids for the parts of a dragon follow its own.
    pub(crate) fn parts_too(&self, m: &mut WorldMob) {
        if !is_dragon(m) {
            return;
        }
        let first = self.next_entity_ids(8);
        if first != m.entity_id + 1 {
            m.entity_id = self.next_entity_ids(9);
        }
    }
}

//! Explosions (`ServerLevel.explode` / `ServerExplosion`): rays, exposure damage, knockback,
//! block drops with decay, chained TNT, fire and wind-burst block triggers.

use atomic_world::sculk::Event;
use super::player_hurt::Blame;
use atomic_data::{block_class, is_instance, BlockClass as C};
use atomic_protocol::items::ItemStack;
use atomic_protocol::packets::*;
use atomic_protocol::types::BlockPos;
use atomic_world::behavior;
use atomic_world::blocks;
use atomic_world::explosion::Sight;
use atomic_world::physics::Aabb;
use atomic_world::section::SectionInterner;
use atomic_world::vredstone::{self as eng, rel, Dir, UPDATE_ALL, UPDATE_LIMIT};
use atomic_world::Dimension;

use super::drops::Drop;
use super::gamerules::rule;
use crate::mob_ai::ProjectileKind;
use crate::tenant::{TenantInner, TenantRuntime};

/// `Level.ExplosionInteraction`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Interaction {
    None,
    /// Beds, anchors, end crystals.
    Block,
    /// Creepers, withers, fireballs.
    Mob,
    Tnt,
    /// Wind charges.
    Trigger,
}

#[derive(Debug, Clone, Copy)]
pub struct Blast {
    pub radius: f32,
    pub fire: bool,
    pub interaction: Interaction,
    /// `getIndirectSourceEntity` (player or mob responsible)
    pub attacker: Option<i32>,
    /// The exploding entity itself (excluded from damage).
    pub source: Option<i32>,
    /// Resistance cap of charged wither skulls.
    pub resistance_cap: Option<f32>,
    /// Rails stay where they are.
    pub spares_rails: bool,
    /// Knockback multiplier of wind.
    pub lift: Option<f32>,
    /// The wind of a breeze sounds different.
    pub breeze: bool,
}

impl Blast {
    pub fn new(radius: f32, interaction: Interaction) -> Self {
        Blast { radius, fire: false, interaction, attacker: None, source: None, resistance_cap: None, spares_rails: false, lift: None, breeze: false }
    }

    pub fn by(mut self, attacker: Option<i32>) -> Self {
        self.attacker = attacker;
        self
    }
}

fn mob_dims(g: &TenantInner, i: usize) -> (f64, f64) {
    let (w, h, _) = crate::mob::dims(&g.mobs[i]);
    (w, h)
}

impl TenantRuntime {
    /// A dragon feels an explosion as a whole and with each of its parts.
    fn blows_on_dragon(&self, g: &mut TenantInner, i: usize, center: [f64; 3], b: &Blast, how: (&impl Fn(f64, f64, f64) -> f64, &impl Fn(f64, f32) -> f32), sight: &mut Sight, dtype: i32) {
        let m = &g.mobs[i];
        let dim = m.dimension;
        let whole = Aabb::of_entity(m.x, m.y, m.z, 16.0, 8.0);
        let parts = crate::mob::dragon::parts(m).into_iter().flatten().enumerate().map(|(k, b)| (b, Some(k as u8)));
        let all: Vec<(Aabb, Option<u8>)> = std::iter::once((whole, None)).chain(parts).collect();
        for (bb, part) in all {
            let at = [(bb.min[0] + bb.max[0]) / 2.0, bb.min[1], (bb.min[2] + bb.max[2]) / 2.0];
            let d = how.0(at[0], at[1], at[2]);
            if d > 1.0 {
                continue;
            }
            let seen = sight.seen(g.world_for_mut(dim), &bb);
            let from = Blame { by: b.attacker, direct: b.source, at: Some(center), part, ..Blame::default() };
            self.hurt_mob_at(g, i, how.1(d, seen), dtype, &from);
        }
    }

    /// `ServerLevel.explode`.
    pub(crate) fn explode(&self, g: &mut TenantInner, dim: Dimension, c: (f64, f64, f64), b: Blast, interner: &SectionInterner) {
        let comp = self.compression;
        let center = [c.0, c.1, c.2];
        let wind = b.interaction == Interaction::Trigger;
        // getDestroyType: drop decay game rules decide DESTROY vs DESTROY_WITH_DECAY
        let (breaks, decay) = match b.interaction {
            Interaction::None => (false, false),
            Interaction::Block => (true, g.rules(dim).get_bool(rule::BLOCK_EXPLOSION_DROP_DECAY)),
            Interaction::Mob => (g.rules(dim).get_bool(rule::MOB_GRIEFING), g.rules(dim).get_bool(rule::MOB_EXPLOSION_DROP_DECAY)),
            Interaction::Tnt => (true, g.rules(dim).get_bool(rule::TNT_EXPLOSION_DROP_DECAY)),
            Interaction::Trigger => (true, false),
        };
        let mut sight = Sight::new(center, b.resistance_cap);
        sight.spares_rails = b.spares_rails;
        let positions = sight.exploded_positions(g.world_for_mut(dim), b.radius, b.fire);
        let mut positions = if breaks { self.may_blow_up(g, dim, center, positions, b.source) } else { positions };
        g.game_event(dim, Event::Explode, center, b.source.unwrap_or(-1), 0);
        let knock = self.blast_entities(g, dim, center, &b, &mut sight, interner);
        drop(sight);

        if breaks {
            // Util.shuffle
            let w = g.world_for_mut(dim);
            for i in (1..positions.len()).rev() {
                let j = w.rand_int(i as u32 + 1) as usize;
                positions.swap(i, j);
            }
            if wind {
                for &p in &positions {
                    self.wind_trigger(g, dim, p, interner);
                }
            } else {
                self.blast_blocks(g, dim, &positions, b.radius, decay, matches!(b.interaction, Interaction::Tnt | Interaction::Mob) && !b.fire, interner);
            }
        }
        if b.fire {
            for &p in &positions {
                let w = g.world_for_mut(dim);
                let fits = w.rand_int(3) == 0
                    && blocks::is_air(w.get_block(p))
                    && atomic_data::state_bits::solid_render(w.get_block(rel(p, Dir::Down)));
                if fits && self.may_light(g, dim, p, atomic_plugin_api::FireCause::Explosion, None) {
                    self.world_act(g, dim, interner, |w, cx| {
                        let f = behavior::fire_state(w, p);
                        eng::set_block(w, cx, p, f, UPDATE_ALL, UPDATE_LIMIT);
                    });
                }
            }
        }

        // ServerExplosion.isSmall()
        let small = b.radius < 2.0 || !breaks;
        let (particle, sound) = if wind {
            (if small { 26 } else { 25 }, if b.breeze { "entity.breeze.wind_burst" } else { "entity.wind_charge.wind_burst" })
        } else {
            (if small { 22 } else { 21 }, "entity.generic.explode")
        };
        let sid = atomic_data::sound_event_id(sound).unwrap_or(0);
        for p in g.players.values() {
            if p.dimension == dim && (p.x - c.0).powi(2) + (p.y - c.1).powi(2) + (p.z - c.2).powi(2) < 4096.0 {
                let kb = knock.iter().find(|k| k.0 == p.entity_id).map(|k| (k.1[0], k.1[1], k.1[2]));
                let _ = p.tx.try_send(encode_explode(c, kb, particle, sid, comp));
            }
        }
    }

    /// `hurtEntities`; returns the knockback of each hit player.
    fn blast_entities(&self, g: &mut TenantInner, dim: Dimension, center: [f64; 3], b: &Blast, sight: &mut Sight, interner: &SectionInterner) -> Vec<(i32, [f64; 3])> {
        let f = (b.radius * 2.0) as f64;
        let wind = b.interaction == Interaction::Trigger;
        let mult = b.lift.map_or(if wind { 1.22f32 as f64 } else { 1.0 }, |l| l as f64);
        let reach = |x: f64, y: f64, z: f64| ((x - center[0]).powi(2) + (y - center[1]).powi(2) + (z - center[2]).powi(2)).sqrt() / f;
        let push = |x: f64, y: f64, z: f64, k: f64| {
            let d = [x - center[0], y - center[1], z - center[2]];
            let l = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
            if l == 0.0 {
                [0.0; 3]
            } else {
                [d[0] / l * k, d[1] / l * k, d[2] / l * k]
            }
        };
        let damage = |d: f64, seen: f32| {
            let d1 = (1.0 - d) * seen as f64;
            ((d1 * d1 + d1) / 2.0 * 7.0 * f + 1.0) as f32
        };
        let dtype = super::living::damage_id(if b.attacker.is_some() { "player_explosion" } else { "explosion" });
        let mut knock = Vec::new();

        let players: Vec<(i32, f64, f64, f64, f64, bool)> = g
            .players
            .values()
            .filter(|p| p.dimension == dim && p.gamemode != 3 && p.vitals.health > 0.0)
            .map(|p| (p.entity_id, p.x, p.y, p.z, if p.pose == 5 { 1.5 } else { 1.8 }, p.gamemode == 1))
            .collect();
        for (eid, x, y, z, h, creative) in players {
            let d = reach(x, y, z);
            if d > 1.0 {
                continue;
            }
            let seen = sight.seen(g.world_for_mut(dim), &Aabb::of_entity(x, y, z, 0.6, h));
            if !wind {
                let from = Blame { by: b.attacker, direct: b.source, at: Some(center), ..Blame::default() };
                self.hurt_player_by(g, eid, damage(d, seen), dtype, &from);
            }
            let resist = g.players.get(&eid).map_or(0.0, |p| super::living::player_attribute(p, "explosion_knockback_resistance"));
            let eye = if h < 1.6 { 1.27 } else { 1.62 };
            let kb = push(x, y + eye, z, (1.0 - d) * seen as f64 * mult * (1.0 - resist));
            if !creative || !wind {
                knock.push((eid, kb));
            }
            // Entity.push
            if g.players.get(&eid).is_some_and(|p| p.hurt_marked) {
                g.shift_player(eid, kb);
            }
            // ServerPlayer.onExplosionHit
            let by = b.source.and_then(|s| g.arrows.iter().find(|a| a.entity_id == s)).map(|a| a.type_name());
            if let Some(p) = g.players.get_mut(&eid) {
                let at = [p.x, p.y, p.z];
                p.moves.thrown(at, by, by == Some("wind_charge"));
                p.moves.watch.pushed(kb);
            }
        }

        let mobs: Vec<i32> = g.mobs.iter().filter(|m| m.dimension == dim && m.health > 0.0 && Some(m.entity_id) != b.source).map(|m| m.entity_id).collect();
        for eid in mobs {
            let Some(i) = g.mobs.iter().position(|m| m.entity_id == eid) else { continue };
            // ArmorStand.ignoreExplosion
            if super::armor_stand::stand(&g.mobs[i]).is_some_and(|s| s.invisible) {
                continue;
            }
            let (x, y, z) = (g.mobs[i].x, g.mobs[i].y, g.mobs[i].z);
            let d = reach(x, y, z);
            if d > 1.0 {
                continue;
            }
            if crate::mob::dragon::is_dragon(&g.mobs[i]) {
                if !wind {
                    self.blows_on_dragon(g, i, center, &b, (&reach, &damage), sight, dtype);
                }
                continue;
            }
            let (w, h) = mob_dims(g, i);
            let seen = sight.seen(g.world_for_mut(dim), &Aabb::of_entity(x, y, z, w, h));
            if !wind {
                let from = Blame { by: b.attacker, direct: b.source, at: Some(center), ..Blame::default() };
                let r = self.hurt_mob_at(g, i, damage(d, seen), dtype, &from);
                if r.died {
                    let seed = g.world_for_mut(dim).rand_u64();
                    self.kill_mob_locked(g, i, b.attacker, seed);
                    continue;
                }
            }
            let resist = super::attributes::attr_id("explosion_knockback_resistance").map_or(0.0, |a| crate::mob::attribute(&g.mobs[i], a));
            let kb = push(x, y + h * 0.85, z, (1.0 - d) * seen as f64 * mult * (1.0 - resist));
            let m = &mut g.mobs[i];
            m.vx += kb[0];
            m.vy += kb[1];
            m.vz += kb[2];
            self.sync_mob_motion(g, i);
        }

        // Items have 5 health; primed TNT and falling blocks are only pushed.
        for i in (0..g.dropped_items.len()).rev() {
            let (idim, x, y, z) = (g.dropped_items[i].dimension, g.dropped_items[i].x, g.dropped_items[i].y, g.dropped_items[i].z);
            let d = reach(x, y, z);
            if idim != dim || d > 1.0 {
                continue;
            }
            let seen = sight.seen(g.world_for_mut(dim), &Aabb::of_entity(x, y, z, 0.25, 0.25));
            if !wind && super::lying::can_be_hurt(&g.dropped_items[i].item, dtype) {
                g.game_event(dim, atomic_world::sculk::Event::EntityDamage, [x, y, z], b.attacker.unwrap_or(-1), 0);
                let it = &mut g.dropped_items[i];
                it.health = (it.health as f32 - damage(d, seen)) as i16;
                if it.health <= 0 {
                    self.spill(g, i);
                    g.dropped_items.remove(i);
                    continue;
                }
            }
            let kb = push(x, y + 0.2125, z, (1.0 - d) * seen as f64 * mult);
            let it = &mut g.dropped_items[i];
            it.vx += kb[0];
            it.vy += kb[1];
            it.vz += kb[2];
        }
        for i in (0..g.xp_orbs.len()).rev() {
            let o = &g.xp_orbs[i];
            let (odim, x, y, z) = (o.dimension, o.x, o.y, o.z);
            let d = reach(x, y, z);
            if odim != dim || d > 1.0 {
                continue;
            }
            let seen = sight.seen(g.world_for_mut(dim), &Aabb::of_entity(x, y, z, 0.5, 0.5));
            let kb = push(x, y + 0.425, z, (1.0 - d) * seen as f64 * mult);
            let o = &mut g.xp_orbs[i];
            if !wind {
                o.health = (o.health as f32 - damage(d, seen)) as i16;
                if o.health <= 0 {
                    g.xp_orbs.remove(i);
                    continue;
                }
            }
            (o.vx, o.vy, o.vz) = (o.vx + kb[0], o.vy + kb[1], o.vz + kb[2]);
        }
        // Vehicles, frames, paintings and crystals
        let tags = super::living::damage_tags(dtype);
        let size = |k: u16| {
            let t = &super::entity_data::VANILLA_ENTITY_TYPES[k as usize];
            (t.width as f64, t.height as f64)
        };
        let vehicles: Vec<(i32, [f64; 3], (f64, f64))> =
            g.vehicles.iter().filter(|v| v.dimension == dim).map(|v| (v.entity_id, [v.x, v.y, v.z], size(v.entity_type_id))).collect();
        let things: Vec<(i32, [f64; 3], (f64, f64))> =
            g.generic_entities.iter().filter(|v| v.dimension == dim).map(|v| (v.entity_id, [v.x, v.y, v.z], size(v.entity_type_id))).collect();
        for (k, (id, p, (w, h))) in vehicles.iter().map(|v| (true, v)).chain(things.iter().map(|v| (false, v))) {
            let d = reach(p[0], p[1], p[2]);
            if d > 1.0 || Some(*id) == b.source {
                continue;
            }
            let seen = sight.seen(g.world_for_mut(dim), &Aabb::of_entity(p[0], p[1], p[2], *w, *h));
            if !wind && seen > 0.0 {
                if k {
                    self.hurt_vehicle(g, *id, damage(d, seen), dtype, b.attacker, interner);
                } else {
                    self.hurt_thing(g, *id, damage(d, seen), dtype, b.attacker, interner);
                }
            }
            if let Some(v) = g.vehicles.iter_mut().find(|v| v.entity_id == *id) {
                let kb = push(p[0], p[1], p[2], (1.0 - d) * seen as f64 * mult);
                (v.vx, v.vy, v.vz) = (v.vx + kb[0], v.vy + kb[1], v.vz + kb[2]);
            }
        }
        for i in 0..g.primed_tnts.len() {
            let t = &g.primed_tnts[i];
            let (tdim, eid, x, y, z) = (t.dimension, t.entity_id, t.x, t.y, t.z);
            let d = reach(x, y, z);
            if tdim != dim || d > 1.0 || Some(eid) == b.source {
                continue;
            }
            let seen = sight.seen(g.world_for_mut(dim), &Aabb::of_entity(x, y, z, 0.98, 0.98));
            let kb = push(x, y, z, (1.0 - d) * seen as f64 * mult);
            let t = &mut g.primed_tnts[i];
            t.vx += kb[0];
            t.vy += kb[1];
            t.vz += kb[2];
        }
        for i in (0..g.arrows.len()).rev() {
            let a = &g.arrows[i];
            let (eid, x, y, z) = (a.entity_id, a.x, a.y, a.z);
            let d = reach(x, y, z);
            if a.dimension != dim || d > 1.0 || Some(eid) == b.source {
                continue;
            }
            let (w, h) = super::entity_tick::projectile_size(&a.kind);
            let bullet = matches!(a.kind, ProjectileKind::ShulkerBullet { .. });
            // AbstractArrow.push, AbstractWindCharge.push
            let still = a.in_ground && a.kind.is_arrow_like()
                || matches!(a.kind, ProjectileKind::WindCharge | ProjectileKind::BreezeWindCharge);
            if !wind && bullet && !g.harmless_to_things(tags, b.attacker) {
                self.pop_bullet(g, eid);
                continue;
            }
            if still {
                continue;
            }
            let seen = sight.seen(g.world_for_mut(dim), &Aabb::of_entity(x, y, z, w, h));
            let kb = push(x, y + h * 0.85, z, (1.0 - d) * seen as f64 * mult);
            let a = &mut g.arrows[i];
            (a.vx, a.vy, a.vz) = (a.vx + kb[0], a.vy + kb[1], a.vz + kb[2]);
        }
        knock
    }

    /// `BlockBehaviour.onExplosionHit` for destructive explosions.
    fn blast_blocks(&self, g: &mut TenantInner, dim: Dimension, positions: &[BlockPos], radius: f32, decay: bool, wakes_bees: bool, interner: &SectionInterner) {
        let mut stacks: Vec<(BlockPos, ItemStack)> = Vec::new();
        let tnt_explodes = g.rules(dim).get_bool(rule::TNT_EXPLODES);
        let drops_on = g.rules(dim).get_bool(rule::DO_TILE_DROPS);
        for &p in positions {
            let st = g.world_for_mut(dim).get_block(p);
            if blocks::is_air(st) {
                continue;
            }
            let tnt = block_class(st) == C::TntBlock;
            if atomic_data::block_def_for_state(st).name == "creaking_heart" {
                self.lose_protector(g, dim, p, Some(-1));
            }
            let (be, extra) = self.take_block_entity(g, dim, p);
            // BeehiveBlock.getDrops: what blows up a hive meets its bees.
            if wakes_bees && block_class(st) == C::BeehiveBlock {
                let bees = extra.as_ref().map(crate::mob::bees::bees_of).unwrap_or_default();
                self.release_these(g, dim, p, st, bees, crate::mob::bees::Release::Emergency, None);
            }
            if !tnt && drops_on {
                let d = Drop { be: be.as_ref(), extra: extra.as_ref(), explosion: decay.then_some(radius), ..Drop::plain(st) };
                for s in self.block_drops(g, dim, p, &d) {
                    merge_stack(&mut stacks, p, s);
                }
            }
            self.set_state(g, dim, interner, p, blocks::AIR, 3);
            if tnt && tnt_explodes {
                self.spawn_primed_tnt_locked(g, dim, p);
                let fuse = 10 + g.world_for_mut(dim).rand_int(20) as u16;
                if let Some(t) = g.primed_tnts.last_mut() {
                    t.fuse_ticks = fuse;
                }
            }
        }
        for (p, s) in stacks {
            self.pop_resource(g, dim, p, s);
        }
    }

    /// Blocks reacting to a wind burst (`explosion.canTriggerBlocks()`).
    fn wind_trigger(&self, g: &mut TenantInner, dim: Dimension, p: BlockPos, interner: &SectionInterner) {
        let st = g.world_for_mut(dim).get_block(p);
        let prop = |n: &str| atomic_data::block_state::get_property(st, n);
        let toggled = |n: &str| {
            let v = if prop(n) == Some("true") { "false" } else { "true" };
            atomic_data::block_state::with_property(st, n, v).unwrap_or(st)
        };
        let name = atomic_data::block_def_for_state(st).name;
        let free = prop("powered") == Some("false") && !name.starts_with("iron_");
        match block_class(st) {
            C::CandleBlock | C::CandleCakeBlock if prop("lit") == Some("true") => {
                self.set_state(g, dim, interner, p, toggled("lit"), 11);
            }
            C::ButtonBlock if prop("powered") == Some("false") => self.world_act(g, dim, interner, |w, cx| eng::set_button(w, cx, p, true, -1, true)),
            C::LeverBlock => self.world_act(g, dim, interner, |w, cx| eng::pull_lever(w, cx, p)),
            C::BellBlock => {
                let f = prop("facing").and_then(Dir::from_name).unwrap_or(Dir::North);
                self.world_act(g, dim, interner, |w, cx| behavior::ring_bell(w, cx, p, st, f, -1));
            }
            _ if is_instance(st, C::DoorBlock) && free && prop("half") == Some("lower") => {
                self.set_state(g, dim, interner, p, toggled("open"), 10);
            }
            _ if is_instance(st, C::TrapDoorBlock) && free => {
                self.set_state(g, dim, interner, p, toggled("open"), 2);
            }
            _ if is_instance(st, C::FenceGateBlock) && free => {
                self.set_state(g, dim, interner, p, toggled("open"), 3);
            }
            _ => {}
        }
    }
}

/// `ServerExplosion.addOrAppendStack` (at most 16 items per merged drop).
fn merge_stack(stacks: &mut Vec<(BlockPos, ItemStack)>, pos: BlockPos, mut s: ItemStack) {
    for (_, t) in stacks.iter_mut() {
        if t.can_stack_with(&s) && t.count < 16 {
            let n = (16 - t.count).min(s.count);
            t.count += n;
            s.count -= n;
            if s.count == 0 {
                return;
            }
        }
    }
    stacks.push((pos, s));
}

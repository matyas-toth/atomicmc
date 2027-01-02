//! Blocks that notice who stands on them, falls on them or is inside them (`Block.stepOn`,
//! `fallOn` and `entityInside`): plates, tripwire, buttons, eggs, farmland, sculk and others.

use super::gamerules::rule;
use crate::tenant::{TenantInner, TenantRuntime};
use atomic_data::{block_class, is_instance, BlockClass as C};
use atomic_protocol::types::BlockPos;
use atomic_world::physics::Aabb;
use atomic_world::sculk::Event;
use atomic_world::vredstone::{self as eng, flag, prop, Kind};
use atomic_world::{behavior, Dimension};
use std::sync::OnceLock;

pub const STEP: u8 = 1;
pub const INSIDE: u8 = 2;
pub const FALL: u8 = 4;

/// What a block notices; 0 for nearly all of them.
#[inline]
pub fn touchy(st: u16) -> u8 {
    static ALL: OnceLock<Vec<u8>> = OnceLock::new();
    let of = |b: &atomic_data::BlockDef| -> u8 {
        let st = b.default_state;
        match b.name {
            "sculk_sensor" | "calibrated_sculk_sensor" | "sculk_shrieker" | "redstone_ore" | "deepslate_redstone_ore" => STEP,
            "turtle_egg" => STEP | FALL,
            "farmland" => FALL,
            "tripwire" | "big_dripleaf" | "lily_pad" | "frogspawn" | "pitcher_crop" | "water_cauldron" | "powder_snow_cauldron" | "powder_snow" => INSIDE,
            _ => match eng::kind(st) {
                Kind::Plate { .. } => INSIDE,
                Kind::Button { .. } if arrows_press(b.name) => INSIDE,
                _ if is_instance(st, C::CropBlock) => INSIDE,
                _ => 0,
            },
        }
    };
    ALL.get_or_init(|| atomic_data::BLOCKS.iter().map(of).collect())[atomic_data::state_to_block_id(st) as usize]
}

/// `BlockSetType.canButtonBeActivatedByArrows`
fn arrows_press(name: &str) -> bool {
    !matches!(name, "stone_button" | "polished_blackstone_button")
}

/// An entity as blocks see it.
#[derive(Debug, Clone, Copy)]
struct Body {
    dim: Dimension,
    kind: &'static str,
    living: bool,
    player: bool,
    careful: bool,
    on_ground: bool,
    burning: bool,
    at: [f64; 3],
    w: f64,
    h: f64,
}

impl Body {
    fn bb(&self) -> Aabb {
        Aabb::of_entity(self.at[0], self.at[1], self.at[2], self.w, self.h)
    }

    /// `Entity.isIgnoringBlockTriggers`
    fn ignores(&self) -> bool {
        matches!(self.kind, "bat" | "block_display" | "item_display" | "text_display" | "interaction" | "marker" | "ominous_item_spawner")
    }
}

fn thing(dim: Dimension, ty: u16, at: [f64; 3], on_ground: bool) -> Body {
    let d = &super::entity_data::VANILLA_ENTITY_TYPES[ty as usize];
    Body { dim, kind: d.name, living: false, player: false, careful: false, on_ground, burning: false, at, w: d.width as f64, h: d.height as f64 }
}

fn named(dim: Dimension, name: &str, at: [f64; 3], on_ground: bool) -> Body {
    thing(dim, atomic_data::entity_id_by_name(name).unwrap_or(0), at, on_ground)
}

/// Every entity of a dimension.
fn each(g: &TenantInner, dim: Dimension, mut f: impl FnMut(i32, &dyn Fn() -> Body)) {
    for p in g.players.values().filter(|p| p.dimension == dim && p.gamemode != 3) {
        f(p.entity_id, &|| player(p));
    }
    for m in g.mobs.iter().filter(|m| m.dimension == dim) {
        f(m.entity_id, &|| mob(m));
    }
    for i in g.dropped_items.iter().filter(|i| i.dimension == dim) {
        f(i.entity_id, &|| named(dim, "item", [i.x, i.y, i.z], i.on_ground));
    }
    for v in g.vehicles.iter().filter(|v| v.dimension == dim) {
        f(v.entity_id, &|| thing(dim, v.entity_type_id, [v.x, v.y, v.z], false));
    }
    for a in g.arrows.iter().filter(|a| a.dimension == dim) {
        f(a.entity_id, &|| named(dim, a.type_name(), [a.x, a.y, a.z], a.in_ground));
    }
    for o in g.xp_orbs.iter().filter(|o| o.dimension == dim) {
        f(o.entity_id, &|| named(dim, "experience_orb", [o.x, o.y, o.z], false));
    }
    for b in g.falling_blocks.iter().filter(|b| b.dimension == dim) {
        f(b.entity_id, &|| named(dim, "falling_block", [b.x, b.y, b.z], false));
    }
    for t in g.primed_tnts.iter().filter(|t| t.dimension == dim) {
        f(t.entity_id, &|| named(dim, "tnt", [t.x, t.y, t.z], t.on_ground));
    }
    for e in g.generic_entities.iter().filter(|e| e.dimension == dim) {
        f(e.entity_id, &|| thing(dim, e.entity_type_id, [e.x, e.y, e.z], false));
    }
}

fn player(p: &crate::tenant::ConnectedPlayer) -> Body {
    let (w, h, _) = super::player_move::dims(p);
    Body {
        dim: p.dimension,
        kind: "player",
        living: true,
        player: true,
        careful: p.vitals.is_sneaking,
        on_ground: p.on_ground,
        burning: p.vitals.fire_ticks > 0,
        at: [p.x, p.y, p.z],
        w,
        h,
    }
}

fn mob(m: &crate::mob_ai::WorldMob) -> Body {
    let (w, h, _) = crate::mob::dims(m);
    let marker = super::armor_stand::stand(m).is_some_and(|s| s.marker());
    Body {
        dim: m.dimension,
        kind: if marker { "marker" } else { m.def().name },
        living: true,
        player: false,
        careful: false,
        on_ground: m.ai.as_ref().is_some_and(|a| a.on_ground),
        burning: m.fire_ticks > 0,
        at: [m.x, m.y, m.z],
        w,
        h,
    }
}

fn body(g: &TenantInner, id: i32) -> Option<Body> {
    if let Some(p) = g.players.get(&id) {
        return Some(player(p));
    }
    if let Some(m) = g.mobs.iter().find(|m| m.entity_id == id) {
        return Some(mob(m));
    }
    let mut out = None;
    for dim in g.dimensions() {
        each(g, dim, |i, b| {
            if i == id {
                out = Some(b());
            }
        });
    }
    out
}

/// Entities that press what is in a box, stopping at `most`.
fn count(g: &TenantInner, dim: Dimension, b: &Aabb, living: bool, most: usize) -> usize {
    let mut n = 0;
    each(g, dim, |_, e| {
        if n < most {
            let e = e();
            n += ((!living || e.living) && !e.ignores() && e.bb().intersects(b)) as usize;
        }
    });
    n
}

fn at_block(pos: BlockPos, b: [f64; 6]) -> Aabb {
    let p = [pos.x as f64, pos.y as f64, pos.z as f64];
    Aabb { min: [p[0] + b[0], p[1] + b[1], p[2] + b[2]], max: [p[0] + b[3], p[1] + b[4], p[2] + b[5]] }
}

/// Bounds of the outline of a block.
fn bounds(pos: BlockPos, st: u16) -> Option<Aabb> {
    let l = atomic_data::outline_boxes(st);
    let first = *l.first()?;
    let all = l.iter().fold(first, |a, b| {
        [a[0].min(b[0]), a[1].min(b[1]), a[2].min(b[2]), a[3].max(b[3]), a[4].max(b[4]), a[5].max(b[5])]
    });
    Some(at_block(pos, all))
}

/// `LayeredCauldronBlock.getEntityInsideCollisionShape`
fn liquid_in_cauldron(pos: BlockPos, st: u16) -> Aabb {
    let level = prop(st, "level").and_then(|v| v.parse::<f64>().ok()).unwrap_or(1.0);
    at_block(pos, [0.125, 0.25, 0.125, 0.875, (6.0 + level * 3.0) / 16.0, 0.875])
}

impl TenantRuntime {
    /// `applyEffectsFromBlocks` of things that have no blocks of their own to look at.
    pub(crate) fn touch_blocks(&self, g: &mut TenantInner, id: i32, dim: Dimension, from: [f64; 3], at: [f64; 3], size: (f64, f64), on_ground: bool) {
        let mut found: Vec<(BlockPos, u16)> = Vec::new();
        {
            let Some(w) = g.world_for(dim) else { return };
            if on_ground {
                let p = BlockPos::new(at[0].floor() as i32, (at[1] - 0.2f32 as f64).floor() as i32, at[2].floor() as i32);
                let st = w.get_block(p);
                if touchy(st) & STEP != 0 {
                    found.push((p, st | 0x8000));
                }
            }
            let (a, b) = (Aabb::of_entity(from[0], from[1], from[2], size.0, size.1), Aabb::of_entity(at[0], at[1], at[2], size.0, size.1));
            let lo = [0, 1, 2].map(|k| (a.min[k].min(b.min[k]) + 1.0e-5).floor() as i32);
            let hi = [0, 1, 2].map(|k| (a.max[k].max(b.max[k]) - 1.0e-5).floor() as i32);
            if (0..3).any(|k| hi[k] - lo[k] > 8) {
                return;
            }
            for x in lo[0]..=hi[0] {
                for y in lo[1]..=hi[1] {
                    for z in lo[2]..=hi[2] {
                        let p = BlockPos::new(x, y, z);
                        let st = w.get_block(p);
                        if touchy(st) & INSIDE != 0 {
                            found.push((p, st));
                        }
                    }
                }
            }
        }
        for (p, st) in found {
            if st & 0x8000 != 0 {
                self.stands_on(g, id, p, st & 0x7FFF);
            } else {
                self.is_inside(g, id, p, st);
            }
        }
    }

    /// `Block.stepOn`
    pub(crate) fn stands_on(&self, g: &mut TenantInner, id: i32, pos: BlockPos, st: u16) {
        let Some(b) = body(g, id) else { return };
        match atomic_data::block_def_for_state(st).name {
            "sculk_sensor" | "calibrated_sculk_sensor" if b.kind != "warden" => g.sensor_stepped(b.dim, pos, id),
            "sculk_shrieker" => self.shrieker_stepped(g, b.dim, pos, id),
            "redstone_ore" | "deepslate_redstone_ore" if !b.careful && !flag(st, "lit") => {
                let interner = self.interner.clone();
                self.set_state(g, b.dim, &interner, pos, eng::setb(st, "lit", true), 3);
            }
            "turtle_egg" if !b.careful => self.egg_breaks(g, id, &b, pos, st, 100),
            _ => {}
        }
    }

    /// The part of `Block.fallOn` that is about the block.
    pub(crate) fn fell_on(&self, g: &mut TenantInner, id: i32, pos: BlockPos, st: u16, distance: f64) {
        let Some(b) = body(g, id) else { return };
        match block_class(st) {
            C::FarmBlock => {
                let hard = (g.world_for_mut(b.dim).rand_f32() as f64) < distance - 0.5;
                let may = b.player || g.rules(b.dim).get_bool(rule::MOB_GRIEFING);
                if hard && b.living && may && b.w * b.w * b.h > 0.512f32 as f64 && self.may_alter(g, id, b.dim, pos) {
                    let interner = self.interner.clone();
                    self.world_act(g, b.dim, &interner, |w, cx| behavior::turn_to_dirt(w, cx, pos));
                }
            }
            C::TurtleEggBlock if !matches!(b.kind, "zombie" | "husk" | "drowned" | "zombie_villager" | "zombified_piglin") => {
                self.egg_breaks(g, id, &b, pos, st, 3);
            }
            _ => {}
        }
    }

    /// `TurtleEggBlock.destroyEgg`
    fn egg_breaks(&self, g: &mut TenantInner, id: i32, b: &Body, pos: BlockPos, st: u16, chance: u32) {
        let may = b.living && !matches!(b.kind, "turtle" | "bat") && (b.player || g.rules(b.dim).get_bool(rule::MOB_GRIEFING));
        if !may || g.world_for_mut(b.dim).rand_int(chance) != 0 || !self.may_alter(g, id, b.dim, pos) {
            return;
        }
        let pitch = 0.9 + g.world_for_mut(b.dim).rand_f32() * 0.2;
        g.play_sound(b.dim, super::sculk::mid(pos).into(), "entity.turtle.egg_break", 4, 0.7, pitch, None, self.compression());
        self.decrease_eggs(g, b.dim, pos, st);
    }

    pub(crate) fn decrease_eggs(&self, g: &mut TenantInner, dim: Dimension, pos: BlockPos, st: u16) {
        let interner = self.interner.clone();
        let n = prop(st, "eggs").and_then(|v| v.parse::<i32>().ok()).unwrap_or(1);
        if n <= 1 {
            self.destroy_block(g, dim, pos, false, &interner);
        } else {
            self.set_state(g, dim, &interner, pos, eng::set(st, "eggs", ["1", "1", "2", "3"][(n - 1).min(3) as usize]), 2);
            g.game_event(dim, Event::BlockDestroy, super::sculk::mid(pos), -1, st);
            g.level_event(dim, 2001, pos, st as i32, false, self.compression());
        }
    }

    /// `BlockState.entityInside`; `st` is a block of which [`touchy`] says so.
    pub(crate) fn is_inside(&self, g: &mut TenantInner, id: i32, pos: BlockPos, st: u16) {
        let Some(b) = body(g, id) else { return };
        let (dim, interner) = (b.dim, self.interner.clone());
        let bb = b.bb().deflate(1.0e-5);
        let griefs = b.player || g.rules(dim).get_bool(rule::MOB_GRIEFING);
        match block_class(st) {
            C::TripWireBlock => {
                if !flag(st, "powered") && !b.ignores() && bounds(pos, st).is_some_and(|s| s.intersects(&bb)) {
                    self.world_act(g, dim, &interner, |w, cx| behavior::tripwire_check(w, cx, pos, true));
                }
            }
            C::BigDripleafBlock => {
                if prop(st, "tilt") == Some("none") && b.on_ground && b.at[1] > pos.y as f64 + 0.6875 {
                    self.world_act(g, dim, &interner, |w, cx| {
                        if !eng::has_neighbor_signal(w, cx, pos) {
                            behavior::dripleaf_tilt(w, cx, pos, st, "unstable");
                        }
                    });
                }
            }
            C::WaterlilyBlock => {
                if (b.kind.ends_with("_boat") || b.kind.ends_with("_raft")) && self.may_alter(g, id, dim, pos) {
                    self.destroy_block(g, dim, pos, true, &interner);
                }
            }
            C::FrogspawnBlock => {
                if b.kind == "falling_block" {
                    self.destroy_block(g, dim, pos, false, &interner);
                }
            }
            C::LayeredCauldronBlock => {
                if b.burning && griefs && g.may_interact(id, dim, pos) && liquid_in_cauldron(pos, st).intersects(&bb) && self.may_alter(g, id, dim, pos) {
                    let wet = if atomic_data::block_def_for_state(st).name == "powder_snow_cauldron" {
                        let level = prop(st, "level").unwrap_or("1");
                        eng::set(atomic_data::default_state_by_name("water_cauldron").unwrap_or(st), "level", level)
                    } else {
                        st
                    };
                    self.lower_cauldron(g, dim, pos, wet, &interner);
                    self.put_out(g, id);
                }
            }
            C::PowderSnowBlock => {
                if b.burning && griefs && g.may_interact(id, dim, pos) && self.may_alter(g, id, dim, pos) {
                    self.destroy_block(g, dim, pos, false, &interner);
                }
            }
            _ => match eng::kind(st) {
                Kind::Plate { weighted } => {
                    let on = if weighted { prop(st, "power") != Some("0") } else { flag(st, "powered") };
                    if !on {
                        self.press_plate(g, dim, pos, id);
                    }
                }
                Kind::Button { .. } => {
                    if !flag(st, "powered") {
                        self.arrow_on_button(g, dim, pos);
                    }
                }
                _ => {
                    // CropBlock and PitcherCropBlock
                    if b.kind == "ravager" && g.rules(dim).get_bool(rule::MOB_GRIEFING) && self.may_alter(g, id, dim, pos) {
                        self.destroy_block(g, dim, pos, true, &interner);
                    }
                }
            },
        }
    }

    fn put_out(&self, g: &mut TenantInner, id: i32) {
        if let Some(p) = g.players.get_mut(&id) {
            p.vitals.fire_ticks = 0;
        } else if let Some(m) = g.mobs.iter_mut().find(|m| m.entity_id == id) {
            m.fire_ticks = 0;
        } else {
            return;
        }
        let Some((dim, at)) = g.place_of(id) else { return };
        let w = g.world_for_mut(dim);
        let pitch = 1.6 + (w.rand_f32() - w.rand_f32()) * 0.4;
        let source = if g.players.contains_key(&id) { 7 } else { 6 };
        g.play_sound(dim, at.into(), "entity.generic.extinguish_fire", source, 0.7, pitch, None, self.compression());
    }

    /// `BasePressurePlateBlock.checkPressed`
    pub(crate) fn press_plate(&self, g: &mut TenantInner, dim: Dimension, pos: BlockPos, by: i32) {
        let st = g.world_for_mut(dim).get_block(pos);
        let b = at_block(pos, [0.0625, 0.0, 0.0625, 0.9375, 0.25, 0.9375]);
        let heavy = |n: usize, most: usize| (n.min(most) as f32 / most as f32 * 15.0).ceil() as u8;
        let signal = match atomic_data::block_def_for_state(st).name {
            "light_weighted_pressure_plate" => heavy(count(g, dim, &b, false, 15), 15),
            "heavy_weighted_pressure_plate" => heavy(count(g, dim, &b, false, 150), 150),
            "stone_pressure_plate" | "polished_blackstone_pressure_plate" => count(g, dim, &b, true, 1) as u8 * 15,
            _ => count(g, dim, &b, false, 1) as u8 * 15,
        };
        let interner = self.interner.clone();
        self.world_act(g, dim, &interner, |w, cx| eng::set_plate(w, cx, pos, signal, by));
    }

    /// `ButtonBlock.checkPressed`
    fn arrow_on_button(&self, g: &mut TenantInner, dim: Dimension, pos: BlockPos) {
        let st = g.world_for_mut(dim).get_block(pos);
        let arrow = bounds(pos, st)
            .and_then(|b| g.arrows.iter().find(|a| a.dimension == dim && a.kind.is_arrow_like() && Aabb::of_entity(a.x, a.y, a.z, 0.5, 0.5).intersects(&b)))
            .map(|a| a.entity_id);
        let interner = self.interner.clone();
        self.world_act(g, dim, &interner, |w, cx| eng::set_button(w, cx, pos, arrow.is_some(), arrow.unwrap_or(-1), true));
    }

    /// The tick of a plate, button or tripwire that is pressed: is anybody still there?
    pub(crate) fn still_pressed(&self, g: &mut TenantInner, dim: Dimension, pos: BlockPos) {
        let st = g.world_for_mut(dim).get_block(pos);
        match eng::kind(st) {
            Kind::Plate { .. } => self.press_plate(g, dim, pos, -1),
            Kind::Button { .. } => self.arrow_on_button(g, dim, pos),
            _ if block_class(st) == C::TripWireBlock => {
                let pressed = bounds(pos, st).is_some_and(|b| count(g, dim, &b, false, 1) > 0);
                let interner = self.interner.clone();
                self.world_act(g, dim, &interner, |w, cx| behavior::tripwire_check(w, cx, pos, pressed));
            }
            _ => {}
        }
    }

    /// `Entity.checkFallDamage` at the end of a fall: what it lands on, and who hears it.
    pub(crate) fn hit_the_ground(&self, g: &mut TenantInner, id: i32, distance: f64, pos: BlockPos) {
        let Some((dim, at)) = g.place_of(id) else { return };
        let st = g.world_for_mut(dim).get_block(pos);
        if touchy(st) & FALL != 0 {
            self.fell_on(g, id, pos, st, distance);
        }
        g.game_event(dim, Event::HitGround, at, id, st);
    }
}

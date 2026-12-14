//! `/attribute`, `/damage`, `/scoreboard` (vanilla `AttributeCommand`, `DamageCommand`,
//! `ScoreboardCommand`).

use atomic_protocol::packets::*;
use atomic_protocol::text::Text;
use atomic_world::section::SectionInterner;
use rustc_hash::FxHashMap;

use super::args::Source;
use super::attributes::{self as at, AttrHolder, Modifier, Op};
use super::cmd_entity::Want;
use super::commands::syntax_error;
use super::nbt::java_double_to_string;
use super::selector::{EntityKind, EntityView};
use crate::tenant::{TenantInner, TenantRuntime};

/// Tenant scoreboard (objectives + scores). Empty = zero heap.
#[derive(Debug, Clone, Default)]
pub struct Scoreboard {
    /// `(name, criteria, display name)`
    pub objectives: Vec<(String, String, String)>,
    pub scores: FxHashMap<(String, String), i32>,
}

fn dnum(v: f64) -> Text {
    Text::lit(java_double_to_string(v))
}

fn objective_text(display: &str) -> Text {
    Text::tr("chat.square_brackets", vec![Text::lit(display)])
}

impl TenantRuntime {
    pub fn vanilla_misc_command(
        &self,
        g: &mut TenantInner,
        src_eid: i32,
        line: &str,
        root: &str,
        a: &[&str],
        interner: &SectionInterner,
    ) -> bool {
        let src = self.player_source(g, src_eid);
        match root {
            "attribute" => self.cmd_attribute(g, src_eid, &src, line, a),
            "damage" => self.cmd_damage(g, src_eid, &src, line, a, interner),
            "scoreboard" => self.cmd_scoreboard(g, src_eid, &src, line, a),
            _ => return false,
        }
        true
    }

    fn holder_of(&self, g: &TenantInner, e: &EntityView) -> Option<AttrHolder> {
        match e.kind {
            EntityKind::Player => Some(AttrHolder::Player),
            EntityKind::Mob => g.mobs.iter().find(|m| m.entity_id == e.eid).map(|m| AttrHolder::Mob(m.entity_type_id)),
            _ => None,
        }
    }

    /// Stored overrides plus active-effect modifiers (what `getAttributeValue` sees).
    fn attr_overrides(&self, g: &TenantInner, e: &EntityView) -> Vec<at::AttrOverride> {
        match e.kind {
            EntityKind::Player => g
                .players
                .get(&e.eid)
                .map(|p| {
                    let effs: Vec<(u8, u8)> = p.vitals.effects.list.iter().map(|x| (x.effect_id, x.amplifier)).collect();
                    let mut ov = at::with_effect_modifiers(&p.attributes, &effs);
                    // Equipment attribute modifiers (armor items: armor / armor_toughness).
                    let (armor, tough) = p.inventory.total_armor();
                    if armor != 0.0 {
                        at::get_mut(&mut ov, at::attr::ARMOR).modifiers.push(Modifier {
                            id: "minecraft:armor.equipment".into(),
                            amount: armor as f64,
                            op: Op::AddValue,
                        });
                    }
                    if tough != 0.0 {
                        at::get_mut(&mut ov, at::attr::ARMOR_TOUGHNESS).modifiers.push(Modifier {
                            id: "minecraft:armor.equipment".into(),
                            amount: tough as f64,
                            op: Op::AddValue,
                        });
                    }
                    ov
                })
                .unwrap_or_default(),
            EntityKind::Mob => g
                .mobs
                .iter()
                .find(|m| m.entity_id == e.eid)
                .and_then(|m| m.ext.as_ref())
                .map(|x| x.attributes.clone())
                .unwrap_or_default(),
            _ => Vec::new(),
        }
    }

    fn attr_overrides_mut<'a>(&self, g: &'a mut TenantInner, e: &EntityView) -> Option<&'a mut Vec<at::AttrOverride>> {
        match e.kind {
            EntityKind::Player => g.players.get_mut(&e.eid).map(|p| &mut p.attributes),
            EntityKind::Mob => g.mobs.iter_mut().find(|m| m.entity_id == e.eid).map(|m| &mut m.ext_mut().attributes),
            _ => None,
        }
    }

    /// Current value of an attribute for an entity (type default when not overridden).
    pub fn attribute_value(&self, g: &TenantInner, e: &EntityView, attr: u8) -> Option<f64> {
        let h = self.holder_of(g, e)?;
        if !at::has_attribute(h, attr) {
            return None;
        }
        Some(at::compute_value(h, attr, at::get(&self.attr_overrides(g, e), attr)))
    }

    fn cmd_attribute(&self, g: &mut TenantInner, src_eid: i32, src: &Source, line: &str, a: &[&str]) {
        let bad = |rt: &Self, g: &mut TenantInner| {
            rt.cmd_failure(g, src_eid, syntax_error(Text::tr("command.unknown.command", vec![]), line, line.len()))
        };
        let [tok, attr_s, rest @ ..] = a else {
            bad(self, g);
            return;
        };
        let Some(t) = self.resolve_targets(g, src_eid, src, tok, Want::SingleEntity, line) else { return };
        let e = &t[0];
        let Some(attr) = at::attr_id(attr_s) else {
            self.cmd_failure(g, src_eid, Text::tr("argument.resource.not_found", vec![Text::lit(*attr_s), Text::lit("minecraft:attribute")]));
            return;
        };
        let aname = Text::tr(format!("attribute.name.{}", at::ATTRIBUTES[attr as usize].0), vec![]);
        let Some(h) = self.holder_of(g, e) else {
            self.cmd_failure(g, src_eid, Text::tr("commands.attribute.failed.entity", vec![e.display_name()]));
            return;
        };
        if !at::has_attribute(h, attr) {
            self.cmd_failure(g, src_eid, Text::tr("commands.attribute.failed.no_attribute", vec![e.display_name(), aname]));
            return;
        }
        let scale = |s: Option<&&str>| s.and_then(|x| x.parse::<f64>().ok()).unwrap_or(1.0);
        match rest {
            ["get", sc @ ..] => {
                let v = at::compute_value(h, attr, at::get(&self.attr_overrides(g, e), attr)) * scale(sc.first());
                self.cmd_success(g, src_eid, Text::tr("commands.attribute.value.get.success", vec![aname, e.display_name(), dnum(v)]), false);
            }
            ["base", "get", sc @ ..] => {
                let base = at::get(&self.attr_overrides(g, e), attr).and_then(|o| o.base).unwrap_or_else(|| at::default_base(h, attr));
                self.cmd_success(
                    g,
                    src_eid,
                    Text::tr("commands.attribute.base_value.get.success", vec![aname, e.display_name(), dnum(base * scale(sc.first()))]),
                    false,
                );
            }
            ["base", "set", v] => {
                let Ok(v) = v.parse::<f64>() else {
                    bad(self, g);
                    return;
                };
                if let Some(list) = self.attr_overrides_mut(g, e) {
                    at::get_mut(list, attr).base = Some(v);
                }
                self.after_attribute_change(g, e, attr);
                self.cmd_success(g, src_eid, Text::tr("commands.attribute.base_value.set.success", vec![aname, e.display_name(), dnum(v)]), true);
            }
            ["base", "reset"] => {
                let d = at::default_base(h, attr);
                if let Some(list) = self.attr_overrides_mut(g, e) {
                    at::get_mut(list, attr).base = None;
                }
                self.after_attribute_change(g, e, attr);
                self.cmd_success(g, src_eid, Text::tr("commands.attribute.base_value.reset.success", vec![aname, e.display_name(), dnum(d)]), true);
            }
            ["modifier", "add", id, amt, op] => {
                let (Ok(amount), Some(op)) = (amt.parse::<f64>(), Op::parse(op)) else {
                    bad(self, g);
                    return;
                };
                let id = if id.contains(':') { id.to_string() } else { format!("minecraft:{id}") };
                let Some(list) = self.attr_overrides_mut(g, e) else { return };
                let o = at::get_mut(list, attr);
                if o.modifiers.iter().any(|m| m.id == id) {
                    self.cmd_failure(
                        g,
                        src_eid,
                        Text::tr("commands.attribute.failed.modifier_already_present", vec![Text::lit(id), aname, e.display_name()]),
                    );
                    return;
                }
                o.modifiers.push(Modifier { id: id.clone(), amount, op });
                self.after_attribute_change(g, e, attr);
                self.cmd_success(g, src_eid, Text::tr("commands.attribute.modifier.add.success", vec![Text::lit(id), aname, e.display_name()]), true);
            }
            ["modifier", "remove", id] => {
                let id = if id.contains(':') { id.to_string() } else { format!("minecraft:{id}") };
                let Some(list) = self.attr_overrides_mut(g, e) else { return };
                let o = at::get_mut(list, attr);
                let before = o.modifiers.len();
                o.modifiers.retain(|m| m.id != id);
                if o.modifiers.len() == before {
                    self.cmd_failure(g, src_eid, Text::tr("commands.attribute.failed.no_modifier", vec![aname, e.display_name(), Text::lit(id)]));
                    return;
                }
                self.after_attribute_change(g, e, attr);
                self.cmd_success(g, src_eid, Text::tr("commands.attribute.modifier.remove.success", vec![Text::lit(id), aname, e.display_name()]), true);
            }
            ["modifier", "value", "get", id, sc @ ..] => {
                let id = if id.contains(':') { id.to_string() } else { format!("minecraft:{id}") };
                let v = at::get(&self.attr_overrides(g, e), attr).and_then(|o| o.modifiers.iter().find(|m| m.id == id)).map(|m| m.amount);
                match v {
                    Some(v) => self.cmd_success(
                        g,
                        src_eid,
                        Text::tr("commands.attribute.modifier.value.get.success", vec![Text::lit(id), aname, e.display_name(), dnum(v * scale(sc.first()))]),
                        false,
                    ),
                    None => self.cmd_failure(g, src_eid, Text::tr("commands.attribute.failed.no_modifier", vec![aname, e.display_name(), Text::lit(id)])),
                }
            }
            _ => bad(self, g),
        }
    }

    /// Side effects of an attribute change (e.g. max health clamps current health).
    fn after_attribute_change(&self, g: &mut TenantInner, e: &EntityView, attr: u8) {
        if attr != at::attr::MAX_HEALTH {
            return;
        }
        let Some(max) = self.attribute_value(g, e, attr) else { return };
        match e.kind {
            EntityKind::Player => {
                if let Some(p) = g.players.get_mut(&e.eid) {
                    if p.vitals.health as f64 > max {
                        p.vitals.health = max as f32;
                        let _ = p.tx.try_send(encode_set_health(p.vitals.health, p.vitals.food, p.vitals.saturation, self.compression));
                    }
                }
            }
            EntityKind::Mob => {
                if let Some(m) = g.mobs.iter_mut().find(|m| m.entity_id == e.eid) {
                    if m.health as f64 > max {
                        m.health = max as f32;
                    }
                }
            }
            _ => {}
        }
    }

    fn cmd_damage(&self, g: &mut TenantInner, src_eid: i32, src: &Source, line: &str, a: &[&str], interner: &SectionInterner) {
        let [tok, amt, rest @ ..] = a else {
            self.cmd_failure(g, src_eid, syntax_error(Text::tr("command.unknown.command", vec![]), line, line.len()));
            return;
        };
        let Some(t) = self.resolve_targets(g, src_eid, src, tok, Want::SingleEntity, line) else { return };
        let e = t[0].clone();
        let Ok(amount) = amt.parse::<f32>() else {
            self.cmd_failure(g, src_eid, syntax_error(Text::tr("parsing.float.invalid", vec![Text::lit(*amt)]), line, line.len()));
            return;
        };
        if amount < 0.0 {
            self.cmd_failure(g, src_eid, syntax_error(Text::tr("argument.float.low", vec![Text::lit("0.0"), Text::lit(*amt)]), line, line.len()));
            return;
        }
        let dtype_name = rest.first().map(|s| s.strip_prefix("minecraft:").unwrap_or(s)).unwrap_or("generic");
        let Some(dtype) = atomic_data::DAMAGE_TYPES.iter().position(|d| d.name == dtype_name) else {
            self.cmd_failure(g, src_eid, Text::tr("argument.resource.not_found", vec![Text::lit(dtype_name), Text::lit("minecraft:damage_type")]));
            return;
        };
        // `by <entity>` attacker (players only are tracked as attackers here)
        let attacker = match rest {
            [_, "by", by_tok, ..] => self
                .resolve_targets(g, src_eid, src, by_tok, Want::SingleEntity, line)
                .and_then(|v| v.first().filter(|x| x.kind == EntityKind::Player).map(|x| x.eid)),
            _ => None,
        };
        let hurt = match e.kind {
            EntityKind::Player => self.damage_player_locked(g, e.eid, amount, dtype as i32, attacker, None),
            EntityKind::Mob => self.hurt_mob_locked(g, e.eid, amount, dtype as i32, attacker, interner),
            _ => false,
        };
        if !hurt {
            self.cmd_failure(g, src_eid, Text::tr("commands.damage.invulnerable", vec![]));
            return;
        }
        self.cmd_success(
            g,
            src_eid,
            Text::tr("commands.damage.success", vec![Text::lit(super::nbt::java_float_to_string(amount)), e.display_name()]),
            true,
        );
    }

    /// Vanilla `LivingEntity.hurtServer` for mobs: invulnerability window via `lastHurt`,
    /// armor absorption (unless bypassed), death handling. Returns whether the hit landed.
    pub fn hurt_mob_locked(
        &self,
        g: &mut TenantInner,
        eid: i32,
        amount: f32,
        dtype: i32,
        attacker: Option<i32>,
        interner: &SectionInterner,
    ) -> bool {
        let Some(idx) = g.mobs.iter().position(|m| m.entity_id == eid) else { return false };
        let from = attacker.and_then(|a| g.players.get(&a).map(|p| (a, p.x, p.z)));
        let r = self.hurt_mob_at(g, idx, amount, dtype, from);
        if r.died {
            let seed = g.meta.world_age as u64 ^ (eid as u64).wrapping_mul(0x2545_F491);
            self.kill_mob_locked(g, idx, attacker, 0, seed, interner);
        }
        if r.hurt {
            self.sync_mob_motion(g, idx);
        }
        r.hurt
    }

    /// `LivingEntity.hurtServer` core on `g.mobs[idx]` (the caller handles death): i-frames,
    /// armor, damage event, and the 0.4 knockback away from `attacker = (eid, x, z)` on a fresh hit.
    pub(crate) fn hurt_mob_at(&self, g: &mut TenantInner, idx: usize, amount: f32, dtype: i32, attacker: Option<(i32, f64, f64)>) -> MobHurt {
        let flags = atomic_data::damage_type_def(dtype).map(|d| d.tag_mask).unwrap_or(0);
        let bypass_invul = flags & atomic_data::damage_flags::BYPASSES_INVULNERABILITY != 0;
        let bypass_armor = flags & atomic_data::damage_flags::BYPASSES_ARMOR != 0;
        let on_ground = mob_on_ground(g, idx);
        let m = &mut g.mobs[idx];
        if m.health <= 0.0 || (m.ext.as_ref().is_some_and(|x| x.invulnerable) && !bypass_invul) {
            return MobHurt::default();
        }
        let mut dealt = amount;
        let fresh;
        if m.invulnerable_ticks > 10 && !bypass_invul {
            let last = m.ext.as_ref().map(|x| x.last_hurt).unwrap_or(0.0);
            if amount <= last {
                return MobHurt::default();
            }
            dealt = amount - last;
            m.ext_mut().last_hurt = amount;
            fresh = false;
        } else {
            m.ext_mut().last_hurt = amount;
            m.invulnerable_ticks = 20;
            fresh = true;
        }
        if !bypass_armor {
            dealt = crate::combat::apply_armor_reduction(dealt, m.def().armor, 0.0);
        }
        m.health -= dealt;
        let (eid, dim) = (m.entity_id, m.dimension);
        if fresh {
            if let Some((aeid, ax, az)) = attacker {
                if flags & atomic_data::damage_flags::NO_KNOCKBACK == 0 {
                    mob_knockback(m, on_ground, 0.4, ax - m.x, az - m.z);
                }
                m.on_damaged(Some(aeid), g.meta.world_age as u64 ^ eid as u64);
            }
            let src = attacker.map(|a| a.0);
            g.broadcast_dim(dim, encode_damage_event(eid, dtype, src, src, self.compression));
        }
        g.broadcast_dim(dim, encode_hurt_animation(eid, 0.0, self.compression));
        MobHurt { hurt: true, fresh, died: g.mobs[idx].health <= 0.0 }
    }

    /// Send the mob's current velocity (`hurtMarked` -> `ClientboundSetEntityMotionPacket`).
    pub(crate) fn sync_mob_motion(&self, g: &mut TenantInner, idx: usize) {
        if let Some(m) = g.mobs.get(idx) {
            let (eid, dim, v) = (m.entity_id, m.dimension, (m.vx, m.vy, m.vz));
            g.broadcast_dim(dim, encode_set_entity_motion(eid, v.0, v.1, v.2, self.compression));
        }
    }

    fn cmd_scoreboard(&self, g: &mut TenantInner, src_eid: i32, src: &Source, line: &str, a: &[&str]) {
        let bad = |rt: &Self, g: &mut TenantInner| {
            rt.cmd_failure(g, src_eid, syntax_error(Text::tr("command.unknown.command", vec![]), line, line.len()))
        };
        let find_obj = |g: &TenantInner, n: &str| g.scoreboard.objectives.iter().find(|o| o.0 == n).cloned();
        match a {
            ["objectives", "add", name, criteria, rest @ ..] => {
                if find_obj(g, name).is_some() {
                    self.cmd_failure(g, src_eid, Text::tr("commands.scoreboard.objectives.add.duplicate", vec![]));
                    return;
                }
                let display = if rest.is_empty() { name.to_string() } else { rest.join(" ") };
                g.scoreboard.objectives.push((name.to_string(), criteria.to_string(), display.clone()));
                self.cmd_success(g, src_eid, Text::tr("commands.scoreboard.objectives.add.success", vec![objective_text(&display)]), true);
            }
            ["objectives", "remove", name] => match find_obj(g, name) {
                Some(o) => {
                    g.scoreboard.objectives.retain(|x| x.0 != *name);
                    g.scoreboard.scores.retain(|(_, obj), _| obj != name);
                    self.cmd_success(g, src_eid, Text::tr("commands.scoreboard.objectives.remove.success", vec![objective_text(&o.2)]), true);
                }
                None => self.cmd_failure(g, src_eid, Text::tr("arguments.objective.notFound", vec![Text::lit(*name)])),
            },
            ["players", op @ ("set" | "add" | "remove" | "get" | "reset"), holder, rest @ ..] => {
                let holders: Vec<(String, Text)> = if holder.starts_with('@') {
                    match self.resolve_targets(g, src_eid, src, holder, Want::Entities, line) {
                        Some(v) => v
                            .iter()
                            .map(|e| (e.name.clone().unwrap_or_else(|| e.uuid.to_string()), e.display_name()))
                            .collect(),
                        None => return,
                    }
                } else {
                    vec![(holder.to_string(), Text::lit(*holder))]
                };
                let Some(obj_name) = rest.first() else {
                    if *op == "reset" {
                        for (h, _) in &holders {
                            g.scoreboard.scores.retain(|(hh, _), _| hh != h);
                        }
                        return;
                    }
                    bad(self, g);
                    return;
                };
                let Some(obj) = find_obj(g, obj_name) else {
                    self.cmd_failure(g, src_eid, Text::tr("arguments.objective.notFound", vec![Text::lit(*obj_name)]));
                    return;
                };
                let ot = objective_text(&obj.2);
                let val = rest.get(1).and_then(|v| v.parse::<i32>().ok());
                match *op {
                    "get" => {
                        let (h, ht) = &holders[0];
                        match g.scoreboard.scores.get(&(h.clone(), obj.0.clone())) {
                            Some(v) => {
                                let v = *v;
                                self.cmd_success(g, src_eid, Text::tr("commands.scoreboard.players.get.success", vec![ht.clone(), Text::lit(v.to_string()), ot]), false);
                            }
                            None => self.cmd_failure(g, src_eid, Text::tr("commands.scoreboard.players.get.null", vec![Text::lit(obj.0.clone()), ht.clone()])),
                        }
                    }
                    "reset" => {
                        for (h, _) in &holders {
                            g.scoreboard.scores.remove(&(h.clone(), obj.0.clone()));
                        }
                    }
                    _ => {
                        let Some(v) = val else {
                            bad(self, g);
                            return;
                        };
                        let mut last = 0;
                        for (h, _) in &holders {
                            let e = g.scoreboard.scores.entry((h.clone(), obj.0.clone())).or_insert(0);
                            *e = match *op {
                                "set" => v,
                                "add" => e.wrapping_add(v),
                                _ => e.wrapping_sub(v),
                            };
                            last = *e;
                        }
                        let single = holders.len() == 1;
                        let msg = match (*op, single) {
                            ("set", true) => Text::tr("commands.scoreboard.players.set.success.single", vec![ot, holders[0].1.clone(), Text::lit(v.to_string())]),
                            ("set", false) => Text::tr("commands.scoreboard.players.set.success.multiple", vec![ot, Text::lit(holders.len().to_string()), Text::lit(v.to_string())]),
                            (k, true) => Text::tr(
                                format!("commands.scoreboard.players.{k}.success.single"),
                                vec![Text::lit(v.to_string()), ot, holders[0].1.clone(), Text::lit(last.to_string())],
                            ),
                            (k, false) => Text::tr(
                                format!("commands.scoreboard.players.{k}.success.multiple"),
                                vec![Text::lit(v.to_string()), ot, Text::lit(holders.len().to_string())],
                            ),
                        };
                        self.cmd_success(g, src_eid, msg, true);
                    }
                }
            }
            _ => bad(self, g),
        }
    }
}

/// Outcome of a mob hurt.
#[derive(Debug, Clone, Copy, Default)]
pub struct MobHurt {
    pub hurt: bool,
    /// A fresh hit (not an i-frame top-up): knockback and damage event were applied.
    pub fresh: bool,
    pub died: bool,
}

/// Whether the mob stands on a collidable block (its feet box touches one just below).
pub(crate) fn mob_on_ground(g: &TenantInner, idx: usize) -> bool {
    let m = &g.mobs[idx];
    let Some(w) = g.world_for(m.dimension) else { return false };
    let s = if m.is_baby { 0.5 } else { 1.0 };
    let bb = atomic_world::physics::Aabb::of_entity(m.x, m.y - 0.01, m.z, m.def().width as f64 * s, 0.01);
    !atomic_world::physics::block_collisions(w, &bb).is_empty()
}

/// `LivingEntity.knockback(strength, x, z)`.
pub(crate) fn mob_knockback(m: &mut crate::mob_ai::WorldMob, on_ground: bool, strength: f64, x: f64, z: f64) {
    let strength = strength * (1.0 - m.def().knockback_res as f64).max(0.0);
    if strength <= 0.0 {
        return;
    }
    let (mut x, mut z) = (x, z);
    if x * x + z * z < 1.0e-5 {
        x = 1.0e-2;
        z = 0.0;
    }
    let len = (x * x + z * z).sqrt();
    let (kx, kz) = (x / len * strength, z / len * strength);
    m.vx = m.vx / 2.0 - kx;
    m.vy = if on_ground { (m.vy / 2.0 + strength).min(0.4) } else { m.vy };
    m.vz = m.vz / 2.0 - kz;
}

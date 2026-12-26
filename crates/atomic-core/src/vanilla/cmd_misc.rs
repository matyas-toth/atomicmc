//! `/attribute`, `/damage`, `/scoreboard` (vanilla `AttributeCommand`, `DamageCommand`,
//! `ScoreboardCommand`).

use super::player_hurt::Blame;
use atomic_protocol::packets::*;
use atomic_protocol::text::Text;
use atomic_world::section::SectionInterner;

use super::args::{parse_vec3, Source};
use super::attributes::{self as at, AttrHolder, Modifier, Op};
use super::cmd_entity::Want;
use super::commands::syntax_error;
use super::nbt::java_double_to_string;
use super::selector::{EntityKind, EntityView};
use crate::tenant::{TenantInner, TenantRuntime};

/// `ObjectiveCriteria.byName`
pub fn criteria_exists(name: &str) -> bool {
    let plain = ["dummy", "trigger", "deathCount", "playerKillCount", "totalKillCount", "health", "food", "air", "armor", "xp", "level"];
    if plain.contains(&name) {
        return true;
    }
    if let Some(c) = name.strip_prefix("teamkill.").or_else(|| name.strip_prefix("killedByTeam.")) {
        return super::server_state::FORMATS[..16].contains(&c);
    }
    let Some((kind, what)) = name.split_once(':') else { return false };
    let what = what.replacen('.', ":", 1);
    let what = what.strip_prefix("minecraft:").unwrap_or(&what);
    match kind.trim_start_matches("minecraft.") {
        "mined" => atomic_data::block_id_by_name(what).is_some(),
        "crafted" | "used" | "broken" | "picked_up" | "dropped" => atomic_data::item_id_by_name(what).is_some(),
        "killed" | "killed_by" => atomic_data::entity_id_by_name(what).is_some(),
        "custom" => true,
        _ => false,
    }
}

fn dnum(v: f64) -> Text {
    Text::lit(java_double_to_string(v))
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
            "scoreboard" => {
                if let Err(e) = self.cmd_scoreboard(g, src_eid, &src, line, a) {
                    self.cmd_failure(g, src_eid, e);
                }
            }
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
    /// Ids of the modifiers an entity has on an attribute.
    pub(crate) fn modifier_ids(&self, g: &TenantInner, eid: i32, attr: u8) -> Vec<String> {
        let Some(e) = g.entity_view(eid) else { return Vec::new() };
        at::get(&self.attr_overrides(g, &e), attr).map(|o| o.modifiers.iter().map(|m| m.id.clone()).collect()).unwrap_or_default()
    }

    fn attr_overrides(&self, g: &TenantInner, e: &EntityView) -> Vec<at::AttrOverride> {
        match e.kind {
            EntityKind::Player => g
                .players
                .get(&e.eid)
                .map(super::living::player_attributes)
                .unwrap_or_default(),
            EntityKind::Mob => g
                .mobs
                .iter()
                .find(|m| m.entity_id == e.eid)
                .map(super::equipment::mob_attributes)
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
            self.cmd_failure(g, src_eid, Text::tr("commands.attribute.failed.entity", vec![e.plain_name()]));
            return;
        };
        if !at::has_attribute(h, attr) {
            self.cmd_failure(g, src_eid, Text::tr("commands.attribute.failed.no_attribute", vec![e.plain_name(), aname]));
            return;
        }
        let scale = |s: Option<&&str>| s.and_then(|x| x.parse::<f64>().ok()).unwrap_or(1.0);
        match rest {
            ["get", sc @ ..] => {
                let v = at::compute_value(h, attr, at::get(&self.attr_overrides(g, e), attr));
                g.result = Some((v * scale(sc.first())) as i32);
                self.cmd_success(g, src_eid, Text::tr("commands.attribute.value.get.success", vec![aname, e.plain_name(), dnum(v)]), false);
            }
            ["base", "get", sc @ ..] => {
                let base = at::get(&self.attr_overrides(g, e), attr).and_then(|o| o.base).unwrap_or_else(|| at::default_base(h, attr));
                g.result = Some((base * scale(sc.first())) as i32);
                self.cmd_success(g, src_eid, Text::tr("commands.attribute.base_value.get.success", vec![aname, e.plain_name(), dnum(base)]), false);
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
                self.cmd_success(g, src_eid, Text::tr("commands.attribute.base_value.set.success", vec![aname, e.plain_name(), dnum(v)]), false);
            }
            ["base", "reset"] => {
                let d = at::default_base(h, attr);
                if let Some(list) = self.attr_overrides_mut(g, e) {
                    at::get_mut(list, attr).base = None;
                }
                self.after_attribute_change(g, e, attr);
                self.cmd_success(g, src_eid, Text::tr("commands.attribute.base_value.reset.success", vec![aname, e.plain_name(), dnum(d)]), false);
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
                        Text::tr("commands.attribute.failed.modifier_already_present", vec![Text::lit(id), aname, e.plain_name()]),
                    );
                    return;
                }
                o.modifiers.push(Modifier { id: id.clone(), amount, op });
                self.after_attribute_change(g, e, attr);
                self.cmd_success(g, src_eid, Text::tr("commands.attribute.modifier.add.success", vec![Text::lit(id), aname, e.plain_name()]), false);
            }
            ["modifier", "remove", id] => {
                let id = if id.contains(':') { id.to_string() } else { format!("minecraft:{id}") };
                let Some(list) = self.attr_overrides_mut(g, e) else { return };
                let o = at::get_mut(list, attr);
                let before = o.modifiers.len();
                o.modifiers.retain(|m| m.id != id);
                if o.modifiers.len() == before {
                    self.cmd_failure(g, src_eid, Text::tr("commands.attribute.failed.no_modifier", vec![aname, e.plain_name(), Text::lit(id)]));
                    return;
                }
                self.after_attribute_change(g, e, attr);
                self.cmd_success(g, src_eid, Text::tr("commands.attribute.modifier.remove.success", vec![Text::lit(id), aname, e.plain_name()]), false);
            }
            ["modifier", "value", "get", id, sc @ ..] => {
                let id = if id.contains(':') { id.to_string() } else { format!("minecraft:{id}") };
                let v = at::get(&self.attr_overrides(g, e), attr).and_then(|o| o.modifiers.iter().find(|m| m.id == id)).map(|m| m.amount);
                match v {
                    Some(v) => {
                        g.result = Some((v * scale(sc.first())) as i32);
                        let args = vec![Text::lit(id), aname, e.plain_name(), dnum(v)];
                        self.cmd_success(g, src_eid, Text::tr("commands.attribute.modifier.value.get.success", args), false)
                    }
                    None => self.cmd_failure(g, src_eid, Text::tr("commands.attribute.failed.no_modifier", vec![aname, e.plain_name(), Text::lit(id)])),
                }
            }
            _ => bad(self, g),
        }
    }

    /// Side effects of an attribute change (e.g. max health clamps current health).
    fn after_attribute_change(&self, g: &mut TenantInner, e: &EntityView, attr: u8) {
        if let Some(p) = g.players.get_mut(&e.eid) {
            // AttributeInstance.setDirty: clients hear of it even when it ends up as it was.
            p.sent.attributes.retain(|o| o.attr != attr);
            p.sent.attr_key = 0;
        }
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
        let mut at = None;
        let (mut direct, mut attacker) = (None, None);
        match rest {
            [_, "at", x, y, z] => at = parse_vec3(&[*x, *y, *z], src, true),
            [_, "by", by, from @ ..] => {
                let Some(d) = self.resolve_targets(g, src_eid, src, by, Want::SingleEntity, line) else { return };
                direct = Some(d[0].eid);
                attacker = direct;
                if let ["from", cause] = from {
                    let Some(c) = self.resolve_targets(g, src_eid, src, cause, Want::SingleEntity, line) else { return };
                    attacker = Some(c[0].eid);
                }
            }
            _ => {}
        }
        let from = match at {
            Some(a) => Blame { at: Some([a.0, a.1, a.2]), ..Blame::default() },
            None => Blame::through(g, attacker, direct),
        };
        let hurt = match e.kind {
            EntityKind::Player => self.hurt_player_by(g, e.eid, amount, dtype as i32, &from),
            EntityKind::Mob => self.hurt_mob_locked(g, e.eid, amount, dtype as i32, &from, interner),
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
        from: &Blame,
        interner: &SectionInterner,
    ) -> bool {
        let Some(idx) = g.mobs.iter().position(|m| m.entity_id == eid) else { return false };
        let r = self.hurt_mob_at(g, idx, amount, dtype, from);
        if r.died {
            let seed = g.meta.world_age as u64 ^ (eid as u64).wrapping_mul(0x2545_F491);
            self.kill_mob_locked(g, idx, from.by, seed, interner);
        }
        if r.marked {
            if let Some(i) = g.mobs.iter().position(|m| m.entity_id == eid) {
                self.sync_mob_motion(g, i);
            }
        }
        r.hurt
    }

    /// Send the mob's current velocity (`hurtMarked` -> `ClientboundSetEntityMotionPacket`).
    pub(crate) fn sync_mob_motion(&self, g: &mut TenantInner, idx: usize) {
        if let Some(m) = g.mobs.get(idx) {
            let (eid, v) = (m.entity_id, (m.vx, m.vy, m.vz));
            g.to_watchers(eid, encode_set_entity_motion(eid, v.0, v.1, v.2, self.compression));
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
    /// `hurtMarked`: clients have to hear how fast it moves now.
    pub marked: bool,
}

/// Whether the mob stands on a collidable block (its feet box touches one just below).
pub(crate) fn mob_on_ground(g: &TenantInner, idx: usize) -> bool {
    let m = &g.mobs[idx];
    if let Some(a) = &m.ai {
        return a.on_ground;
    }
    let Some(w) = g.world_for(m.dimension) else { return false };
    let s = if m.is_baby { 0.5 } else { 1.0 };
    let bb = atomic_world::physics::Aabb::of_entity(m.x, m.y - 0.01, m.z, m.def().width as f64 * s, 0.01);
    !atomic_world::physics::block_collisions(w, &bb).is_empty()
}

/// `LivingEntity.knockback(strength, x, z)`.
pub(crate) fn mob_knockback(m: &mut crate::mob_ai::WorldMob, on_ground: bool, strength: f64, d: [f64; 2], any: impl FnMut() -> f64) {
    let strength = strength * (1.0 - crate::mob::attribute(m, super::attributes::attr::KNOCKBACK_RESISTANCE));
    if strength <= 0.0 || crate::mob::creaking::frozen(m) {
        return;
    }
    let v = super::player_hurt::pushed([m.vx, m.vy, m.vz], on_ground, strength, d, any);
    (m.vx, m.vy, m.vz) = (v[0], v[1], v[2]);
}

//! Entity-targeting vanilla commands: `tp`/`teleport`, `kill`, `gamemode`, `clear`, `effect`, `xp`.

use atomic_protocol::ids::damage_type_id;
use atomic_protocol::items::ItemStack;
use atomic_protocol::packets::*;
use atomic_protocol::text::Text;
use atomic_world::Dimension;
use rustc_hash::FxHashSet;

use super::args::{parse_vec3, Source};
use super::commands::syntax_error;
use super::selector::{EntityKind, EntityView, Selector};
use crate::tenant::{TenantInner, TenantRuntime};
use crate::worlds::config::Spot;
use atomic_plugin_api::TeleportCause;

/// `damage_type` registry id of `minecraft:generic_kill` (sorted registry order).
pub const GENERIC_KILL: i32 = 19;

pub enum Want {
    Entities,
    Players,
    SingleEntity,
    SinglePlayer,
}

fn fmt_f(v: f64) -> Text {
    Text::lit(format!("{v:.6}"))
}

pub fn gamemode_name(gm: u8) -> &'static str {
    match gm {
        0 => "survival",
        1 => "creative",
        2 => "adventure",
        _ => "spectator",
    }
}

impl TenantRuntime {
    /// The `CommandSourceStack` of a player.
    pub fn player_source(&self, g: &TenantInner, eid: i32) -> Source {
        if let Some(s) = g.exec_source {
            return s;
        }
        match g.players.get(&eid) {
            Some(p) => Source {
                entity: Some(eid),
                dim: p.dimension,
                pos: (p.x, p.y, p.z),
                rot: (p.yaw, p.pitch),
                eye_height: 1.62f32 as f64,
                eyes: false,
            },
            None => Source { entity: None, dim: Dimension::OVERWORLD, pos: (0.0, 0.0, 0.0), rot: (0.0, 0.0), eye_height: 0.0, eyes: false },
        }
    }

    /// Resolve an entity/player argument with vanilla error semantics. On error the failure has
    /// already been sent and `None` is returned.
    pub fn resolve_targets(&self, g: &mut TenantInner, src_eid: i32, src: &Source, tok: &str, want: Want, _line: &str) -> Option<Vec<EntityView>> {
        match self.targets(g, src, tok, want) {
            Ok(l) => Some(l),
            Err(e) => {
                self.cmd_failure(g, src_eid, e);
                None
            }
        }
    }

    /// `EntityArgument`: whom a selector finds, or what to say when that is nobody.
    pub fn targets(&self, g: &TenantInner, src: &Source, tok: &str, want: Want) -> Result<Vec<EntityView>, Text> {
        let sel = Selector::parse(tok)?;
        let players_only = matches!(want, Want::Players | Want::SinglePlayer);
        if matches!(want, Want::SingleEntity | Want::SinglePlayer) && !sel.is_single() {
            return Err(Text::tr(if players_only { "argument.player.toomany" } else { "argument.entity.toomany" }, vec![]));
        }
        let seed = g.meta.world_age as u64 ^ 0x9E37_79B9_7F4A_7C15;
        let nbt_ok = |e: &EntityView, snbt: &str| -> bool {
            use super::nbt::{parse_snbt_compound, Tag};
            parse_snbt_compound(snbt).is_ok_and(|want| Tag::Compound(want).matches_partial(&Tag::Compound(g.entity_nbt(e, false))))
        };
        let mut found = sel.resolve(g, src, &nbt_ok, seed);
        if players_only {
            found.retain(|e| e.kind == EntityKind::Player);
        }
        if found.is_empty() {
            return Err(Text::tr(if players_only { "argument.entity.notfound.player" } else { "argument.entity.notfound.entity" }, vec![]));
        }
        Ok(found)
    }

    /// [`Self::teleport_entity_locked`] for a command, which plugins may keep from teleporting a player. `false` if one did.
    pub(crate) fn command_teleports(
        &self, g: &mut TenantInner, e: &EntityView, dim: Dimension, pos: (f64, f64, f64), rot: Option<(f32, f32)>, rel: u32,
    ) -> bool {
        if let Some(p) = g.players.get(&e.eid) {
            let to = Spot::of([pos.0, pos.1, pos.2], rot.unwrap_or((p.yaw, p.pitch)));
            if !self.may_teleport(g, e.eid, dim, to, TeleportCause::Command) {
                return false;
            }
        }
        self.teleport_entity_locked(g, e, dim, pos, rot, rel);
        true
    }

    /// Move any entity to `(x, y, z)` with optional rotation, broadcasting the right packet.
    pub fn teleport_entity_locked(
        &self,
        g: &mut TenantInner,
        e: &EntityView,
        dim: Dimension,
        pos: (f64, f64, f64),
        rot: Option<(f32, f32)>,
        rel: u32,
    ) {
        let comp = self.compression;
        let (pos, rot) = if e.kind == EntityKind::Player {
            (pos, rot)
        } else {
            // calculateAbsolute: the way there is added to where the entity is.
            use super::player_move::relative as r;
            let go = |own: f64, v: f64, bit: u32| if rel & bit != 0 { own + (v - own) } else { v };
            let turn = |own: f32, v: f32, bit: u32| if rel & bit != 0 { own + crate::mob::wrap_degrees(v - own) } else { crate::mob::wrap_degrees(v) };
            let own = g.rotation(e.eid);
            (
                (go(e.pos.0, pos.0, r::X), go(e.pos.1, pos.1, r::Y), go(e.pos.2, pos.2, r::Z)),
                rot.map(|(y, p)| (turn(own.0, y, r::Y_ROT), turn(own.1, p, r::X_ROT).clamp(-90.0, 90.0))),
            )
        };
        match e.kind {
            EntityKind::Player if dim != e.dim => {
                // Cross-dimension: applied after the tenant lock is released (chunk streaming).
                let cur = g.players.get(&e.eid).map(|p| (p.yaw, p.pitch)).unwrap_or((0.0, 0.0));
                g.pending_dim_teleports.push((e.eid, dim, pos, rot.unwrap_or(cur)));
            }
            EntityKind::Player => {
                if let Some(p) = g.players.get_mut(&e.eid) {
                    use super::player_move::{relative as r, send_teleport};
                    let pick = |v: f64, own: f64, bit: u32| if rel & bit != 0 { v - own } else { v };
                    let to = [pick(pos.0, p.x, r::X), pick(pos.1, p.y, r::Y), pick(pos.2, p.z, r::Z)];
                    let (to_rot, bits) = match rot {
                        Some((y, x)) => (
                            (
                                if rel & r::Y_ROT != 0 { crate::mob::wrap_degrees(y - p.yaw) } else { y },
                                if rel & r::X_ROT != 0 { crate::mob::wrap_degrees(x - p.pitch) } else { x },
                            ),
                            rel,
                        ),
                        None => ((0.0, 0.0), rel | r::Y_ROT | r::X_ROT),
                    };
                    send_teleport(p, to, to_rot, bits, comp);
                    p.on_ground = true;
                }
                self.follow_player(g, e.eid);
            }
            _ => {
                g.arrived(dim, pos.0, pos.2);
                match e.kind {
                    EntityKind::Mob => {
                        if let Some(m) = g.mobs.iter_mut().find(|m| m.entity_id == e.eid) {
                            if m.dimension != dim {
                                m.dimension = dim;
                                m.ai = None;
                            }
                            m.x = pos.0;
                            m.y = pos.1;
                            m.z = pos.2;
                            if let Some((yaw, _)) = rot {
                                m.yaw = yaw;
                            }
                            if let Some(a) = &mut m.ai {
                                a.pitch = rot.map_or(a.pitch, |r| r.1);
                                a.sent.pos = [pos.0, pos.1, pos.2];
                            }
                        }
                    }
                    EntityKind::Vehicle => {
                        if let Some(v) = g.vehicles.iter_mut().find(|v| v.entity_id == e.eid) {
                            v.dimension = dim;
                            v.x = pos.0;
                            v.y = pos.1;
                            v.z = pos.2;
                            (v.yaw, v.pitch) = rot.unwrap_or((v.yaw, v.pitch));
                        }
                    }
                    EntityKind::Item => {
                        if let Some(v) = g.dropped_items.iter_mut().find(|v| v.entity_id == e.eid) {
                            v.dimension = dim;
                            v.x = pos.0;
                            v.y = pos.1;
                            v.z = pos.2;
                        }
                    }
                    EntityKind::Tnt => {
                        if let Some(v) = g.primed_tnts.iter_mut().find(|v| v.entity_id == e.eid) {
                            v.dimension = dim;
                            v.x = pos.0;
                            v.y = pos.1;
                            v.z = pos.2;
                        }
                    }
                    EntityKind::FallingBlock => {
                        if let Some(v) = g.falling_blocks.iter_mut().find(|v| v.entity_id == e.eid) {
                            v.dimension = dim;
                            v.x = pos.0;
                            v.y = pos.1;
                            v.z = pos.2;
                        }
                    }
                    EntityKind::XpOrb => {
                        if let Some(v) = g.xp_orbs.iter_mut().find(|v| v.entity_id == e.eid) {
                            v.dimension = dim;
                            v.x = pos.0;
                            v.y = pos.1;
                            v.z = pos.2;
                        }
                    }
                    EntityKind::Projectile => {
                        if let Some(v) = g.arrows.iter_mut().find(|v| v.entity_id == e.eid) {
                            v.dimension = dim;
                            v.x = pos.0;
                            v.y = pos.1;
                            v.z = pos.2;
                        }
                    }
                    EntityKind::Generic => {
                        if let Some(v) = g.generic_entities.iter_mut().find(|v| v.entity_id == e.eid) {
                            v.dimension = dim;
                            v.x = pos.0;
                            v.y = pos.1;
                            v.z = pos.2;
                            if let Some((yaw, pitch)) = rot {
                                v.yaw = yaw;
                                v.pitch = pitch;
                            }
                        }
                    }
                    EntityKind::Player => unreachable!(),
                }
            }
        }
    }

    /// `Entity.lookAt`
    pub(crate) fn look_at(&self, g: &mut TenantInner, eid: i32, eyes: bool, to: (f64, f64, f64), at: Option<(i32, bool)>) {
        let Some(e) = g.entity_view(eid) else { return };
        let up = if eyes { g.eye_height(&e) } else { 0.0 };
        let rot = super::cmd_execute::look((e.pos.0, e.pos.1 + up, e.pos.2), to);
        let Some(p) = g.players.get_mut(&eid) else {
            self.teleport_entity_locked(g, &e, e.dim, e.pos, Some(rot), 0);
            return;
        };
        (p.yaw, p.pitch) = rot;
        let _ = p.tx.try_send(atomic_protocol::types::build_packet(atomic_protocol::ids::play_cb::PLAYER_LOOK_AT, self.compression, |w| {
            w.write_varint(eyes as i32);
            w.write_f64(to.0);
            w.write_f64(to.1);
            w.write_f64(to.2);
            w.write_bool(at.is_some());
            if let Some((id, eyes)) = at {
                w.write_varint(id);
                w.write_varint(eyes as i32);
            }
        }));
    }

    /// Discard a non-living entity (vanilla `Entity.discard()`).
    pub(crate) fn discard_entity_locked(&self, g: &mut TenantInner, e: &EntityView) {
        match e.kind {
            EntityKind::Vehicle => g.vehicles.retain(|v| v.entity_id != e.eid),
            EntityKind::Item => g.dropped_items.retain(|v| v.entity_id != e.eid),
            EntityKind::Tnt => g.primed_tnts.retain(|v| v.entity_id != e.eid),
            EntityKind::Projectile => g.arrows.retain(|v| v.entity_id != e.eid),
            EntityKind::XpOrb => g.xp_orbs.retain(|v| v.entity_id != e.eid),
            EntityKind::FallingBlock => g.falling_blocks.retain(|v| v.entity_id != e.eid),
            EntityKind::Generic => {
                let c = g.generic_entities.iter().find(|v| v.entity_id == e.eid && v.kind() == "end_crystal").map(|v| (v.dimension, [v.x, v.y, v.z]));
                g.generic_entities.retain(|v| v.entity_id != e.eid);
                if let Some((dim, at)) = c {
                    self.crystal_gone(g, dim, e.eid, at, None);
                }
            }
            EntityKind::Player | EntityKind::Mob => return,
        }
    }

    /// The same for many: every list is only gone through once.
    pub(crate) fn discard_entities_locked<'a>(&self, g: &mut TenantInner, all: impl Iterator<Item = &'a EntityView>) {
        let (one_by_one, all): (Vec<_>, Vec<_>) =
            all.partition(|e| matches!(e.kind, EntityKind::Generic | EntityKind::Player | EntityKind::Mob));
        let gone: FxHashSet<i32> = all.iter().map(|e| e.eid).collect();
        if !gone.is_empty() {
            g.vehicles.retain(|v| !gone.contains(&v.entity_id));
            g.dropped_items.retain(|v| !gone.contains(&v.entity_id));
            g.primed_tnts.retain(|v| !gone.contains(&v.entity_id));
            g.arrows.retain(|v| !gone.contains(&v.entity_id));
            g.xp_orbs.retain(|v| !gone.contains(&v.entity_id));
            g.falling_blocks.retain(|v| !gone.contains(&v.entity_id));
        }
        for e in one_by_one {
            self.discard_entity_locked(g, e);
        }
    }

    /// Returns `true` if handled.
    pub fn vanilla_entity_command(
        &self,
        g: &mut TenantInner,
        src_eid: i32,
        line: &str,
        root: &str,
        a: &[&str],
    ) -> bool {
        let src = self.player_source(g, src_eid);
        match root {
            "tp" | "teleport" => self.cmd_teleport(g, src_eid, &src, line, a),
            "kill" => self.cmd_kill(g, src_eid, &src, line, a),
            "gamemode" => self.cmd_gamemode(g, src_eid, &src, line, a),
            "clear" => self.cmd_clear(g, src_eid, &src, line, a),
            "effect" => self.cmd_effect(g, src_eid, &src, line, a),
            "recipe" => self.cmd_recipe(g, src_eid, &src, line, a),
            "advancement" => self.cmd_advancement(g, src_eid, &src, line, a),
            "xp" | "experience" => self.cmd_xp(g, src_eid, &src, line, a),
            _ => return false,
        }
        true
    }

    fn cmd_teleport(&self, g: &mut TenantInner, src_eid: i32, src: &Source, line: &str, a: &[&str]) {
        let self_view = || -> Option<EntityView> {
            src.entity.and_then(|e| g.entity_view(e))
        };
        // Forms: <location> | <destination> | <targets> <location> [<yaw> <pitch>] | <targets> <destination>
        let (targets, rest): (Vec<EntityView>, &[&str]) = match a.len() {
            0 => {
                self.cmd_failure(g, src_eid, syntax_error(Text::tr("command.unknown.command", vec![]), line, line.len()));
                return;
            }
            1 => {
                let Some(me) = self_view() else { return };
                (vec![me], a)
            }
            3 if parse_vec3(a, src, true).is_some() => {
                let Some(me) = self_view() else { return };
                (vec![me], a)
            }
            _ => {
                let Some(t) = self.resolve_targets(g, src_eid, src, a[0], Want::Entities, line) else {
                    return;
                };
                (t, &a[1..])
            }
        };
        if rest.len() == 1 {
            // Entity destination
            let Some(dest) = self.resolve_targets(g, src_eid, src, rest[0], Want::SingleEntity, line) else {
                return;
            };
            let d = &dest[0];
            let rot = Some(g.rotation(d.eid));
            for t in &targets {
                self.command_teleports(g, t, d.dim, d.pos, rot, 0);
            }
            g.result = Some(targets.len() as i32);
            let msg = if targets.len() == 1 {
                Text::tr("commands.teleport.success.entity.single", vec![targets[0].display_name(), d.display_name()])
            } else {
                Text::tr(
                    "commands.teleport.success.entity.multiple",
                    vec![Text::arg(targets.len()), d.display_name()],
                )
            };
            self.cmd_success(g, src_eid, msg, true);
            return;
        }
        let Some(pos) = parse_vec3(rest, src, true) else {
            self.cmd_failure(g, src_eid, syntax_error(Text::tr("argument.pos3d.incomplete", vec![]), line, line.len()));
            return;
        };
        if pos.0.abs() > 30_000_000.0 || pos.2.abs() > 30_000_000.0 || pos.1.abs() > 20_000_000.0 {
            self.cmd_failure(g, src_eid, Text::tr("commands.teleport.invalidPosition", vec![]));
            return;
        }
        // Whom to look at, or where to.
        let look = match rest.get(3..) {
            Some(["facing", "entity", who, anchor @ ..]) => match self.targets(g, src, who, Want::SingleEntity) {
                Ok(l) => {
                    let eyes = anchor.first() == Some(&"eyes");
                    let up = if eyes { g.eye_height(&l[0]) } else { 0.0 };
                    Some(((l[0].pos.0, l[0].pos.1 + up, l[0].pos.2), Some((l[0].eid, eyes))))
                }
                Err(e) => {
                    self.cmd_failure(g, src_eid, e);
                    return;
                }
            },
            Some(["facing", x, y, z]) => parse_vec3(&[x, y, z], src, true).map(|p| (p, None)),
            _ => None,
        };
        let rot = if rest.len() >= 5 && look.is_none() {
            let parse = |s: &str, base: f32| -> Option<f32> {
                if let Some(r) = s.strip_prefix('~') {
                    Some(base + if r.is_empty() { 0.0 } else { r.parse::<f32>().ok()? })
                } else {
                    s.parse::<f32>().ok()
                }
            };
            match (parse(rest[3], src.rot.0), parse(rest[4], src.rot.1)) {
                (Some(y), Some(p)) => Some((y, p.clamp(-90.0, 90.0))),
                _ => {
                    self.cmd_failure(g, src_eid, syntax_error(Text::tr("argument.rotation.incomplete", vec![]), line, line.len()));
                    return;
                }
            }
        } else {
            None
        };
        // TeleportCommand.getRelatives
        let rel = {
            use super::player_move::relative as r;
            let is = |i: usize| rest.get(i).is_some_and(|s| s.starts_with(['~', '^']));
            let mut b = 0;
            for (i, bits) in [(0, r::X | r::DELTA_X), (1, r::Y | r::DELTA_Y), (2, r::Z | r::DELTA_Z), (3, r::Y_ROT), (4, r::X_ROT)] {
                b |= if is(i) { bits } else { 0 };
            }
            b
        };
        for t in &targets {
            let deferred = t.kind == EntityKind::Player && t.dim != src.dim;
            let went = self.command_teleports(g, t, src.dim, pos, rot, rel);
            if let Some((to, at)) = look.filter(|_| went) {
                if deferred {
                    g.pending_dim_looks.push((t.eid, src.eyes, to, at));
                } else {
                    self.look_at(g, t.eid, src.eyes, to, at);
                }
            }
        }
        g.result = Some(targets.len() as i32);
        let msg = if targets.len() == 1 {
            Text::tr(
                "commands.teleport.success.location.single",
                vec![targets[0].display_name(), fmt_f(pos.0), fmt_f(pos.1), fmt_f(pos.2)],
            )
        } else {
            Text::tr(
                "commands.teleport.success.location.multiple",
                vec![Text::arg(targets.len()), fmt_f(pos.0), fmt_f(pos.1), fmt_f(pos.2)],
            )
        };
        self.cmd_success(g, src_eid, msg, true);
    }

    fn cmd_kill(&self, g: &mut TenantInner, src_eid: i32, src: &Source, line: &str, a: &[&str]) {
        let targets = match a.first() {
            None => match src.entity.and_then(|e| g.entity_view(e)) {
                Some(me) => vec![me],
                None => return,
            },
            Some(tok) => match self.resolve_targets(g, src_eid, src, tok, Want::Entities, line) {
                Some(t) => t,
                None => return,
            },
        };
        let n = targets.len();
        let single_name = targets[0].display_name();
        for t in &targets {
            match t.kind {
                EntityKind::Player => {
                    self.damage_player_locked(g, t.eid, f32::MAX, GENERIC_KILL, None);
                }
                EntityKind::Mob => {
                    if let Some(idx) = g.mobs.iter().position(|m| m.entity_id == t.eid) {
                        let seed = g.meta.world_age as u64 ^ (t.eid as u64).wrapping_mul(0x9E37_79B9);
                        // LivingEntity.kill: endless damage that nothing withstands
                        if !crate::mob::dragon::is_dragon(&g.mobs[idx]) {
                            self.hurt_mob_at(g, idx, f32::MAX, GENERIC_KILL, &super::player_hurt::Blame::default());
                        }
                        self.kill_mob_locked(g, idx, None, seed);
                    }
                }
                _ => {}
            }
        }
        self.discard_entities_locked(g, targets.iter().filter(|t| !matches!(t.kind, EntityKind::Player | EntityKind::Mob)));
        g.result = Some(n as i32);
        let msg = if n == 1 {
            Text::tr("commands.kill.success.single", vec![single_name])
        } else {
            Text::tr("commands.kill.success.multiple", vec![Text::arg(n)])
        };
        self.cmd_success(g, src_eid, msg, true);
    }

    fn cmd_gamemode(&self, g: &mut TenantInner, src_eid: i32, src: &Source, line: &str, a: &[&str]) {
        let Some(gm) = a.first().and_then(|m| match *m {
            "survival" => Some(0u8),
            "creative" => Some(1),
            "adventure" => Some(2),
            "spectator" => Some(3),
            _ => None,
        }) else {
            self.cmd_failure(g, src_eid, syntax_error(Text::tr("argument.gamemode.invalid", vec![Text::lit(a.first().copied().unwrap_or(""))]), line, line.len()));
            return;
        };
        let targets: Vec<EntityView> = match a.get(1) {
            None => src.entity.and_then(|e| g.entity_view(e)).into_iter().collect(),
            Some(tok) => match self.resolve_targets(g, src_eid, src, tok, Want::Players, line) {
                Some(t) => t,
                None => return,
            },
        };
        let comp = self.compression;
        let mode_text = Text::tr(format!("gameMode.{}", gamemode_name(gm)), vec![]);
        for t in targets {
            if !self.set_gamemode(g, t.eid, gm) {
                continue;
            }
            if Some(t.eid) == src.entity {
                self.cmd_success(g, src_eid, Text::tr("commands.gamemode.success.self", vec![mode_text.clone()]), true);
            } else {
                if g.rules(src.dim).get_bool(super::gamerules::rule::SEND_COMMAND_FEEDBACK) {
                    if let Some(p) = g.players.get(&t.eid) {
                        let _ = p.tx.try_send(encode_system_chat_text(
                            &Text::tr("gameMode.changed", vec![mode_text.clone()]),
                            false,
                            comp,
                        ));
                    }
                }
                self.cmd_success(
                    g,
                    src_eid,
                    Text::tr("commands.gamemode.success.other", vec![t.display_name(), mode_text.clone()]),
                    true,
                );
            }
        }
    }

    fn cmd_clear(&self, g: &mut TenantInner, src_eid: i32, src: &Source, line: &str, a: &[&str]) {
        let targets: Vec<EntityView> = match a.first() {
            None => src.entity.and_then(|e| g.entity_view(e)).into_iter().collect(),
            Some(tok) => match self.resolve_targets(g, src_eid, src, tok, Want::Players, line) {
                Some(t) => t,
                None => return,
            },
        };
        let pred = match a.get(1) {
            None => super::cmd_execute::item_predicate("*"),
            Some(spec) => super::cmd_execute::item_predicate(spec),
        };
        let Some(pred) = pred else {
            self.cmd_failure(g, src_eid, syntax_error(Text::tr("command.unknown.command", vec![]), line, line.len()));
            return;
        };
        let max: i32 = match a.get(2) {
            None => -1,
            Some(s) => match s.parse::<i32>() {
                Ok(v) if v >= 0 => v,
                _ => {
                    self.cmd_failure(g, src_eid, syntax_error(Text::tr("parsing.int.invalid", vec![Text::lit(*s)]), line, line.len()));
                    return;
                }
            },
        };
        let mut total: i32 = 0;
        for t in &targets {
            let Some(p) = g.players.get_mut(&t.eid) else { continue };
            let mut removed = 0i32;
            let inv = &mut p.inventory;
            // Vanilla `Inventory.clearOrCountMatchingItems` + carried item + 2x2 crafting grid.
            let visit = |s: &mut ItemStack, removed: &mut i32| {
                if s.is_empty() || !pred(s) {
                    return;
                }
                let c = s.count as i32;
                if max < 0 {
                    *removed += c;
                    *s = ItemStack::EMPTY;
                } else if max == 0 {
                    *removed += c;
                } else {
                    let take = c.min(max - *removed).max(0);
                    *removed += take;
                    s.count -= take as u8;
                    if s.count == 0 {
                        *s = ItemStack::EMPTY;
                    }
                }
            };
            // The hotbar comes first and what is worn last.
            for i in (36..45).chain(9..36).chain([8, 7, 6, 5, 45]) {
                if max > 0 && removed >= max {
                    break;
                }
                visit(&mut inv.slots[i], &mut removed);
            }
            if !(max > 0 && removed >= max) {
                visit(&mut inv.cursor, &mut removed);
            }
            for i in 1..=4 {
                if max > 0 && removed >= max {
                    break;
                }
                visit(&mut inv.slots[i], &mut removed);
            }
            if max != 0 {
                inv.recompute_player_craft_output();
            }
            total += removed;
        }
        g.survival_dirty = true;
        if total == 0 {
            let msg = if targets.len() == 1 {
                Text::tr("clear.failed.single", vec![Text::lit(targets[0].name.clone().unwrap_or_default())])
            } else {
                Text::tr("clear.failed.multiple", vec![Text::arg(targets.len())])
            };
            self.cmd_failure(g, src_eid, msg);
            return;
        }
        let test = max == 0;
        g.result = Some(total);
        let msg = match (test, targets.len() == 1) {
            (true, true) => Text::tr("commands.clear.test.single", vec![Text::arg(total), targets[0].display_name()]),
            (true, false) => Text::tr("commands.clear.test.multiple", vec![Text::arg(total), Text::arg(targets.len())]),
            (false, true) => Text::tr("commands.clear.success.single", vec![Text::arg(total), targets[0].display_name()]),
            (false, false) => Text::tr("commands.clear.success.multiple", vec![Text::arg(total), Text::arg(targets.len())]),
        };
        self.cmd_success(g, src_eid, msg, true);
    }

    fn cmd_effect(&self, g: &mut TenantInner, src_eid: i32, src: &Source, line: &str, a: &[&str]) {
        match a {
            ["clear"] | ["clear", _] | ["clear", _, _] => {
                let targets: Vec<EntityView> = match a.get(1) {
                    None => src.entity.and_then(|e| g.entity_view(e)).into_iter().collect(),
                    Some(tok) => match self.resolve_targets(g, src_eid, src, tok, Want::Entities, line) {
                        Some(t) => t,
                        None => return,
                    },
                };
                let specific = match a.get(2) {
                    None => None,
                    Some(n) => {
                        let n = n.strip_prefix("minecraft:").unwrap_or(n);
                        match atomic_data::status_effect_by_name(n) {
                            Some(d) => Some(d),
                            None => {
                                self.cmd_failure(g, src_eid, Text::tr("argument.resource.not_found", vec![Text::lit(n), Text::lit("minecraft:mob_effect")]));
                                return;
                            }
                        }
                    }
                };
                let mut count = 0usize;
                for t in &targets {
                    let e = match g.players.get_mut(&t.eid) {
                        Some(p) => &mut p.vitals.effects,
                        None => match g.mobs.iter_mut().find(|m| m.entity_id == t.eid) {
                            Some(m) if m.ext.is_some() => &mut m.ext_mut().effects,
                            _ => continue,
                        },
                    };
                    let had = match specific {
                        Some(d) => e.has(d.id),
                        None => !e.list.is_empty(),
                    };
                    match specific {
                        Some(d) => e.remove(d.id),
                        None => e.clear(),
                    }
                    if had {
                        count += 1;
                    }
                }
                g.result = Some(count as i32).filter(|n| *n > 0);
                match (specific, count) {
                    (None, 0) => self.cmd_failure(g, src_eid, Text::tr("commands.effect.clear.everything.failed", vec![])),
                    (Some(_), 0) => self.cmd_failure(g, src_eid, Text::tr("commands.effect.clear.specific.failed", vec![])),
                    (None, _) => {
                        let msg = if targets.len() == 1 {
                            Text::tr("commands.effect.clear.everything.success.single", vec![targets[0].display_name()])
                        } else {
                            Text::tr("commands.effect.clear.everything.success.multiple", vec![Text::arg(targets.len())])
                        };
                        self.cmd_success(g, src_eid, msg, true);
                    }
                    (Some(d), _) => {
                        let ename = Text::tr(format!("effect.minecraft.{}", d.name), vec![]);
                        let msg = if targets.len() == 1 {
                            Text::tr("commands.effect.clear.specific.success.single", vec![ename, targets[0].display_name()])
                        } else {
                            Text::tr("commands.effect.clear.specific.success.multiple", vec![ename, Text::arg(targets.len())])
                        };
                        self.cmd_success(g, src_eid, msg, true);
                    }
                }
            }
            ["give", tok, eff, rest @ ..] => {
                let Some(targets) = self.resolve_targets(g, src_eid, src, tok, Want::Entities, line) else { return };
                let en = eff.strip_prefix("minecraft:").unwrap_or(eff);
                let Some(def) = atomic_data::status_effect_by_name(en) else {
                    self.cmd_failure(g, src_eid, Text::tr("argument.resource.not_found", vec![Text::lit(en), Text::lit("minecraft:mob_effect")]));
                    return;
                };
                let instant = matches!(en, "instant_health" | "instant_damage" | "saturation");
                let duration: i32 = match rest.first() {
                    None => if instant { 1 } else { 600 },
                    Some(&"infinite") => -1,
                    Some(s) => match s.parse::<i32>() {
                        Ok(v) if (1..=1_000_000).contains(&v) => if instant { v } else { v * 20 },
                        _ => {
                            self.cmd_failure(g, src_eid, syntax_error(Text::tr("argument.integer.low", vec![Text::lit("1"), Text::lit(*s)]), line, line.len()));
                            return;
                        }
                    },
                };
                let amp: u8 = match rest.get(1) {
                    None => 0,
                    Some(s) => match s.parse::<i32>() {
                        Ok(v) if (0..=255).contains(&v) => v as u8,
                        _ => {
                            self.cmd_failure(g, src_eid, syntax_error(Text::tr("argument.integer.big", vec![Text::lit("255"), Text::lit(*s)]), line, line.len()));
                            return;
                        }
                    },
                };
                let hide = rest.get(2) == Some(&"true");
                let flags = if hide { 0 } else { crate::combat::effect_flag::SHOWN };
                let new = crate::combat::ActiveEffect { effect_id: def.id, amplifier: amp, duration_ticks: duration, flags };
                let mut applied = 0usize;
                for t in &targets {
                    if let Some(p) = g.players.get_mut(&t.eid) {
                        applied += p.vitals.effects.add_effect(new) as usize;
                        if !instant && def.id == crate::combat::effect_id::ABSORPTION {
                            p.vitals.absorption = p.vitals.absorption.max(4.0 * (amp as f32 + 1.0));
                        }
                    } else if let Some(m) = g.mobs.iter_mut().find(|m| m.entity_id == t.eid) {
                        applied += m.ext_mut().effects.add_effect(new) as usize;
                    }
                }
                if applied == 0 {
                    self.cmd_failure(g, src_eid, Text::tr("commands.effect.give.failed", vec![]));
                    return;
                }
                g.result = Some(applied as i32);
                let ename = Text::tr(format!("effect.minecraft.{}", def.name), vec![]);
                let secs = Text::lit((duration / 20).to_string());
                let msg = if targets.len() == 1 {
                    Text::tr("commands.effect.give.success.single", vec![ename, targets[0].display_name(), secs])
                } else {
                    Text::tr("commands.effect.give.success.multiple", vec![ename, Text::arg(targets.len()), secs])
                };
                self.cmd_success(g, src_eid, msg, true);
            }
            _ => self.cmd_failure(g, src_eid, syntax_error(Text::tr("command.unknown.command", vec![]), line, line.len())),
        }
    }

    fn cmd_xp(&self, g: &mut TenantInner, src_eid: i32, src: &Source, line: &str, a: &[&str]) {
        let comp = self.compression;
        let (op, tok, amount, unit) = match a {
            ["query", tok] => ("query", *tok, 0i32, "points"),
            ["query", tok, u] => ("query", *tok, 0, *u),
            [op @ ("add" | "set"), tok, n] | [op @ ("add" | "set"), tok, n, "points"] => match n.parse::<i32>() {
                Ok(v) => (*op, *tok, v, "points"),
                Err(_) => {
                    self.cmd_failure(g, src_eid, syntax_error(Text::tr("parsing.int.invalid", vec![Text::lit(*n)]), line, line.len()));
                    return;
                }
            },
            [op @ ("add" | "set"), tok, n, "levels"] => match n.parse::<i32>() {
                Ok(v) => (*op, *tok, v, "levels"),
                Err(_) => {
                    self.cmd_failure(g, src_eid, syntax_error(Text::tr("parsing.int.invalid", vec![Text::lit(*n)]), line, line.len()));
                    return;
                }
            },
            _ => {
                self.cmd_failure(g, src_eid, syntax_error(Text::tr("command.unknown.command", vec![]), line, line.len()));
                return;
            }
        };
        if unit != "points" && unit != "levels" {
            self.cmd_failure(g, src_eid, syntax_error(Text::tr("command.unknown.command", vec![]), line, line.len()));
            return;
        }
        let want = if op == "query" { Want::SinglePlayer } else { Want::Players };
        let Some(targets) = self.resolve_targets(g, src_eid, src, tok, want, line) else { return };
        if op == "query" {
            let Some(p) = g.players.get(&targets[0].eid) else { return };
            let v = if unit == "points" {
                (p.vitals.xp_progress * p.vitals.xp_needed_for_next_level() as f32).floor() as i32
            } else {
                p.vitals.xp_level
            };
            let name = targets[0].display_name();
            g.result = Some(v);
            self.cmd_success(g, src_eid, Text::tr(format!("commands.experience.query.{unit}"), vec![name, Text::arg(v)]), false);
            return;
        }
        if op == "set" && unit == "points" {
            for t in &targets {
                if let Some(p) = g.players.get(&t.eid) {
                    if amount >= p.vitals.xp_needed_for_next_level() {
                        self.cmd_failure(g, src_eid, Text::tr("commands.experience.set.points.invalid", vec![]));
                        return;
                    }
                }
            }
        }
        for t in &targets {
            let Some(p) = g.players.get_mut(&t.eid) else { continue };
            match (op, unit) {
                ("add", "points") => p.vitals.give_experience_points(amount),
                ("add", _) => p.vitals.give_experience_levels(amount),
                ("set", "points") => p.vitals.set_experience_points(amount),
                _ => p.vitals.set_experience_levels(amount),
            }
            let _ = p.tx.try_send(encode_set_experience(p.vitals.xp_progress, p.vitals.xp_level, p.vitals.xp_total, comp));
        }
        g.survival_dirty = true;
        let key = format!(
            "commands.experience.{op}.{unit}.success.{}",
            if targets.len() == 1 { "single" } else { "multiple" }
        );
        let who = if targets.len() == 1 { targets[0].display_name() } else { Text::arg(targets.len()) };
        g.result = Some(targets.len() as i32);
        self.cmd_success(g, src_eid, Text::tr(key, vec![Text::arg(amount), who]), true);
    }

    /// Damage type sanity: `GENERIC_KILL` must be `minecraft:generic_kill`.
    pub fn _assert_generic_kill() -> bool {
        atomic_data::damage_type_def(GENERIC_KILL).is_some_and(|d| d.name == "generic_kill")
            && damage_type_id::GENERIC == 18
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn generic_kill_registry_id() {
        assert!(crate::tenant::TenantRuntime::_assert_generic_kill());
    }
}

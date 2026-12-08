//! Entity-targeting vanilla commands: `tp`/`teleport`, `kill`, `gamemode`, `clear`, `effect`, `xp`.

use atomic_protocol::ids::damage_type_id;
use atomic_protocol::items::ItemStack;
use atomic_protocol::packets::*;
use atomic_protocol::text::Text;
use atomic_world::Dimension;

use super::args::{parse_vec3, Source};
use super::commands::syntax_error;
use super::selector::{EntityKind, EntityView, Selector};
use crate::tenant::{TenantInner, TenantRuntime};
use atomic_world::section::SectionInterner;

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
                eye_height: 1.62,
            },
            None => Source { entity: None, dim: Dimension::Overworld, pos: (0.0, 0.0, 0.0), rot: (0.0, 0.0), eye_height: 0.0 },
        }
    }

    /// Resolve an entity/player argument with vanilla error semantics. On error the failure has
    /// already been sent and `None` is returned.
    pub fn resolve_targets(
        &self,
        g: &mut TenantInner,
        src_eid: i32,
        src: &Source,
        tok: &str,
        want: Want,
        line: &str,
    ) -> Option<Vec<EntityView>> {
        let sel = match Selector::parse(tok) {
            Ok(s) => s,
            Err(msg) => {
                let cursor = line.find(tok).unwrap_or(0);
                self.cmd_failure(g, src_eid, syntax_error(msg, line, cursor));
                return None;
            }
        };
        let players_only = matches!(want, Want::Players | Want::SinglePlayer);
        if players_only && !sel.players_only() && sel.uses_selector && !tok.starts_with("@s") {
            // vanilla: argument.player.entities when a players-only argument gets an entity selector
            if tok.starts_with("@e") || tok.starts_with("@n") {
                self.cmd_failure(g, src_eid, Text::tr("argument.player.entities", vec![]));
                return None;
            }
        }
        if matches!(want, Want::SingleEntity | Want::SinglePlayer) && !sel.is_single() {
            let key = if players_only { "argument.player.toomany" } else { "argument.entity.toomany" };
            self.cmd_failure(g, src_eid, Text::tr(key, vec![]));
            return None;
        }
        let seed = g.meta.world_age as u64 ^ 0x9E37_79B9_7F4A_7C15;
        let nbt_ok = |e: &EntityView, snbt: &str| -> bool {
            match super::nbt::parse_snbt_compound(snbt) {
                Ok(want) => super::nbt::Tag::Compound(want)
                    .matches_partial(&super::nbt::Tag::Compound(super::entity_nbt::entity_nbt(g, e))),
                Err(_) => false,
            }
        };
        let mut found = sel.resolve(g, src, &nbt_ok, seed);
        if players_only {
            found.retain(|e| e.kind == EntityKind::Player);
        }
        if found.is_empty() {
            let key = if players_only { "argument.entity.notfound.player" } else { "argument.entity.notfound.entity" };
            self.cmd_failure(g, src_eid, Text::tr(key, vec![]));
            return None;
        }
        Some(found)
    }

    /// Move any entity to `(x, y, z)` with optional rotation, broadcasting the right packet.
    pub fn teleport_entity_locked(
        &self,
        g: &mut TenantInner,
        e: &EntityView,
        pos: (f64, f64, f64),
        rot: Option<(f32, f32)>,
    ) {
        let comp = self.compression;
        match e.kind {
            EntityKind::Player if g.exec_source.is_some_and(|s| s.dim != e.dim) => {
                // Cross-dimension: applied after the tenant lock is released (chunk streaming).
                let dim = g.exec_source.map(|s| s.dim).unwrap_or(e.dim);
                let cur = g.players.get(&e.eid).map(|p| (p.yaw, p.pitch)).unwrap_or((0.0, 0.0));
                g.pending_dim_teleports.push((e.eid, dim, pos, rot.unwrap_or(cur)));
            }
            EntityKind::Player => {
                if let Some(p) = g.players.get_mut(&e.eid) {
                    p.x = pos.0;
                    p.y = pos.1;
                    p.z = pos.2;
                    if let Some((yaw, pitch)) = rot {
                        p.yaw = yaw;
                        p.pitch = pitch;
                    }
                    let _ = p.tx.try_send(encode_sync_player_position(2, pos.0, pos.1, pos.2, p.yaw, p.pitch, comp));
                }
                let (yaw, pitch) = g.players.get(&e.eid).map(|p| (p.yaw, p.pitch)).unwrap_or((0.0, 0.0));
                let pkt = encode_teleport_entity(e.eid, pos.0, pos.1, pos.2, yaw, pitch, false, comp);
                for (eid, p) in g.players.iter() {
                    if *eid != e.eid && p.dimension == e.dim {
                        let _ = p.tx.try_send(pkt.clone());
                    }
                }
            }
            _ => {
                let mut yaw_out = rot.map(|r| r.0).unwrap_or(0.0);
                let pitch_out = rot.map(|r| r.1).unwrap_or(0.0);
                match e.kind {
                    EntityKind::Mob => {
                        if let Some(m) = g.mobs.iter_mut().find(|m| m.entity_id == e.eid) {
                            m.x = pos.0;
                            m.y = pos.1;
                            m.z = pos.2;
                            if let Some((yaw, _)) = rot {
                                m.yaw = yaw;
                            }
                            yaw_out = m.yaw;
                        }
                    }
                    EntityKind::Vehicle => {
                        if let Some(v) = g.vehicles.iter_mut().find(|v| v.entity_id == e.eid) {
                            v.x = pos.0;
                            v.y = pos.1;
                            v.z = pos.2;
                        }
                    }
                    EntityKind::Item => {
                        if let Some(v) = g.dropped_items.iter_mut().find(|v| v.entity_id == e.eid) {
                            v.x = pos.0;
                            v.y = pos.1;
                            v.z = pos.2;
                        }
                    }
                    EntityKind::Tnt => {
                        if let Some(v) = g.primed_tnts.iter_mut().find(|v| v.entity_id == e.eid) {
                            v.x = pos.0;
                            v.y = pos.1;
                            v.z = pos.2;
                        }
                    }
                    EntityKind::FallingBlock => {
                        if let Some(v) = g.falling_blocks.iter_mut().find(|v| v.entity_id == e.eid) {
                            v.x = pos.0;
                            v.y = pos.1;
                            v.z = pos.2;
                        }
                    }
                    EntityKind::XpOrb => {
                        if let Some(v) = g.xp_orbs.iter_mut().find(|v| v.entity_id == e.eid) {
                            v.x = pos.0;
                            v.y = pos.1;
                            v.z = pos.2;
                        }
                    }
                    EntityKind::Projectile => {
                        if let Some(v) = g.arrows.iter_mut().find(|v| v.entity_id == e.eid) {
                            v.x = pos.0;
                            v.y = pos.1;
                            v.z = pos.2;
                        }
                    }
                    EntityKind::Cloud => {
                        if let Some(v) = g.area_clouds.iter_mut().find(|v| v.entity_id == e.eid) {
                            v.x = pos.0;
                            v.y = pos.1;
                            v.z = pos.2;
                        }
                    }
                    EntityKind::Generic => {
                        if let Some(v) = g.generic_entities.iter_mut().find(|v| v.entity_id == e.eid) {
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
                g.broadcast_dim(e.dim, encode_teleport_entity(e.eid, pos.0, pos.1, pos.2, yaw_out, pitch_out, false, comp));
            }
        }
    }

    /// Discard a non-living entity (vanilla `Entity.discard()`).
    fn discard_entity_locked(&self, g: &mut TenantInner, e: &EntityView) {
        match e.kind {
            EntityKind::Vehicle => g.vehicles.retain(|v| v.entity_id != e.eid),
            EntityKind::Item => g.dropped_items.retain(|v| v.entity_id != e.eid),
            EntityKind::Tnt => g.primed_tnts.retain(|v| v.entity_id != e.eid),
            EntityKind::Projectile => g.arrows.retain(|v| v.entity_id != e.eid),
            EntityKind::XpOrb => g.xp_orbs.retain(|v| v.entity_id != e.eid),
            EntityKind::FallingBlock => g.falling_blocks.retain(|v| v.entity_id != e.eid),
            EntityKind::Cloud => g.area_clouds.retain(|v| v.entity_id != e.eid),
            EntityKind::Generic => g.generic_entities.retain(|v| v.entity_id != e.eid),
            EntityKind::Player | EntityKind::Mob => return,
        }
        g.broadcast_dim(e.dim, encode_remove_entities(&[e.eid], self.compression));
    }

    /// Returns `true` if handled.
    pub fn vanilla_entity_command(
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
            "tp" | "teleport" => self.cmd_teleport(g, src_eid, &src, line, a),
            "kill" => self.cmd_kill(g, src_eid, &src, line, a, interner),
            "gamemode" => self.cmd_gamemode(g, src_eid, &src, line, a),
            "clear" => self.cmd_clear(g, src_eid, &src, line, a),
            "effect" => self.cmd_effect(g, src_eid, &src, line, a),
            "xp" | "experience" => self.cmd_xp(g, src_eid, &src, line, a),
            _ => return false,
        }
        true
    }

    fn cmd_teleport(&self, g: &mut TenantInner, src_eid: i32, src: &Source, line: &str, a: &[&str]) {
        let self_view = || -> Option<EntityView> {
            g.entity_views().into_iter().find(|e| Some(e.eid) == src.entity)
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
            let rot = if d.kind == EntityKind::Player {
                g.players.get(&d.eid).map(|p| (p.yaw, p.pitch))
            } else {
                None
            };
            for t in &targets {
                self.teleport_entity_locked(g, t, d.pos, rot);
            }
            let msg = if targets.len() == 1 {
                Text::tr("commands.teleport.success.entity.single", vec![targets[0].display_name(), d.display_name()])
            } else {
                Text::tr(
                    "commands.teleport.success.entity.multiple",
                    vec![Text::lit(targets.len().to_string()), d.display_name()],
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
        let rot = if rest.len() >= 5 {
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
        for t in &targets {
            self.teleport_entity_locked(g, t, pos, rot);
        }
        let msg = if targets.len() == 1 {
            Text::tr(
                "commands.teleport.success.location.single",
                vec![targets[0].display_name(), fmt_f(pos.0), fmt_f(pos.1), fmt_f(pos.2)],
            )
        } else {
            Text::tr(
                "commands.teleport.success.location.multiple",
                vec![Text::lit(targets.len().to_string()), fmt_f(pos.0), fmt_f(pos.1), fmt_f(pos.2)],
            )
        };
        self.cmd_success(g, src_eid, msg, true);
    }

    fn cmd_kill(&self, g: &mut TenantInner, src_eid: i32, src: &Source, line: &str, a: &[&str], interner: &SectionInterner) {
        let targets = match a.first() {
            None => match g.entity_views().into_iter().find(|e| Some(e.eid) == src.entity) {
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
                    self.damage_player_locked(g, t.eid, f32::MAX, GENERIC_KILL, None, None);
                }
                EntityKind::Mob => {
                    if let Some(idx) = g.mobs.iter().position(|m| m.entity_id == t.eid) {
                        let seed = g.meta.world_age as u64 ^ (t.eid as u64).wrapping_mul(0x9E37_79B9);
                        self.kill_mob_locked(g, idx, None, 0, seed, interner);
                    }
                }
                _ => self.discard_entity_locked(g, t),
            }
        }
        let msg = if n == 1 {
            Text::tr("commands.kill.success.single", vec![single_name])
        } else {
            Text::tr("commands.kill.success.multiple", vec![Text::lit(n.to_string())])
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
            None => g.entity_views().into_iter().filter(|e| Some(e.eid) == src.entity).collect(),
            Some(tok) => match self.resolve_targets(g, src_eid, src, tok, Want::Players, line) {
                Some(t) => t,
                None => return,
            },
        };
        let comp = self.compression;
        let mode_text = Text::tr(format!("gameMode.{}", gamemode_name(gm)), vec![]);
        for t in targets {
            let changed = match g.players.get_mut(&t.eid) {
                Some(p) if p.gamemode != gm => {
                    p.gamemode = gm;
                    let _ = p.tx.try_send(encode_game_event(3, gm as f32, comp));
                    let ab = match gm {
                        1 => 0x0D,
                        3 => 0x07,
                        _ => 0x00,
                    };
                    let _ = p.tx.try_send(encode_player_abilities(ab, 0.05, 0.1, comp));
                    Some(p.uuid)
                }
                _ => None,
            };
            let Some(uuid) = changed else { continue };
            let info = encode_player_info_gamemode(uuid, gm, comp);
            for p in g.players.values() {
                let _ = p.tx.try_send(info.clone());
            }
            if Some(t.eid) == src.entity {
                self.cmd_success(g, src_eid, Text::tr("commands.gamemode.success.self", vec![mode_text.clone()]), true);
            } else {
                if g.gamerules.get_bool(super::gamerules::rule::SEND_COMMAND_FEEDBACK) {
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
            None => g.entity_views().into_iter().filter(|e| Some(e.eid) == src.entity).collect(),
            Some(tok) => match self.resolve_targets(g, src_eid, src, tok, Want::Players, line) {
                Some(t) => t,
                None => return,
            },
        };
        // Item predicate: item id or #tag (components ignored for now).
        let pred: Box<dyn Fn(&ItemStack) -> bool> = match a.get(1) {
            None => Box::new(|_| true),
            Some(spec) => {
                let base = spec.split(['[', '{']).next().unwrap_or(spec);
                if base == "*" {
                    Box::new(|_| true)
                } else if let Some(tag) = base.strip_prefix('#') {
                    let tag = tag.strip_prefix("minecraft:").unwrap_or(tag);
                    match atomic_data::generated::tags::ITEM_TAG_NAMES.iter().find(|(n, _)| *n == tag) {
                        Some(&(_, tid)) => Box::new(move |s: &ItemStack| atomic_data::item_has_tag(tid, s.item_id as u16)),
                        None => {
                            self.cmd_failure(g, src_eid, Text::tr("arguments.item.tag.unknown", vec![Text::lit(tag)]));
                            return;
                        }
                    }
                } else {
                    let name = base.strip_prefix("minecraft:").unwrap_or(base);
                    match atomic_data::item_id_by_name(name) {
                        Some(id) => Box::new(move |s: &ItemStack| s.item_id == id as i32),
                        None => {
                            self.cmd_failure(g, src_eid, Text::tr("argument.item.id.invalid", vec![Text::lit(name)]));
                            return;
                        }
                    }
                }
            }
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
        let comp = self.compression;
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
            for i in 5..inv.slots.len() {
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
            let sid = inv.next_state_id();
            let _ = p.tx.try_send(encode_container_set_content(0, sid, &inv.slots, inv.cursor, comp));
            total += removed;
        }
        g.survival_dirty = true;
        if total == 0 {
            let msg = if targets.len() == 1 {
                Text::tr("clear.failed.single", vec![Text::lit(targets[0].name.clone().unwrap_or_default())])
            } else {
                Text::tr("clear.failed.multiple", vec![Text::lit(targets.len().to_string())])
            };
            self.cmd_failure(g, src_eid, msg);
            return;
        }
        let test = max == 0;
        let msg = match (test, targets.len() == 1) {
            (true, true) => Text::tr("commands.clear.test.single", vec![Text::lit(total.to_string()), targets[0].display_name()]),
            (true, false) => Text::tr("commands.clear.test.multiple", vec![Text::lit(total.to_string()), Text::lit(targets.len().to_string())]),
            (false, true) => Text::tr("commands.clear.success.single", vec![Text::lit(total.to_string()), targets[0].display_name()]),
            (false, false) => Text::tr("commands.clear.success.multiple", vec![Text::lit(total.to_string()), Text::lit(targets.len().to_string())]),
        };
        self.cmd_success(g, src_eid, msg, true);
    }

    fn cmd_effect(&self, g: &mut TenantInner, src_eid: i32, src: &Source, line: &str, a: &[&str]) {
        let comp = self.compression;
        match a {
            ["clear"] | ["clear", _] | ["clear", _, _] => {
                let targets: Vec<EntityView> = match a.get(1) {
                    None => g.entity_views().into_iter().filter(|e| Some(e.eid) == src.entity).collect(),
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
                    let Some(p) = g.players.get_mut(&t.eid) else { continue };
                    let had = match specific {
                        Some(d) => {
                            let had = p.vitals.effects.has(d.id);
                            p.vitals.effects.remove(d.id);
                            had
                        }
                        None => {
                            let had = !p.vitals.effects.list.is_empty();
                            p.vitals.effects.clear();
                            had
                        }
                    };
                    for ev in p.vitals.effects.take_sync_events() {
                        if let crate::combat::EffectSyncEvent::Remove { effect_id } = ev {
                            let _ = p.tx.try_send(encode_remove_mob_effect(t.eid, effect_id, comp));
                        }
                    }
                    if had {
                        count += 1;
                    }
                }
                match (specific, count) {
                    (None, 0) => self.cmd_failure(g, src_eid, Text::tr("commands.effect.clear.everything.failed", vec![])),
                    (Some(_), 0) => self.cmd_failure(g, src_eid, Text::tr("commands.effect.clear.specific.failed", vec![])),
                    (None, _) => {
                        let msg = if targets.len() == 1 {
                            Text::tr("commands.effect.clear.everything.success.single", vec![targets[0].display_name()])
                        } else {
                            Text::tr("commands.effect.clear.everything.success.multiple", vec![Text::lit(targets.len().to_string())])
                        };
                        self.cmd_success(g, src_eid, msg, true);
                    }
                    (Some(d), _) => {
                        let ename = Text::tr(format!("effect.minecraft.{}", d.name), vec![]);
                        let msg = if targets.len() == 1 {
                            Text::tr("commands.effect.clear.specific.success.single", vec![ename, targets[0].display_name()])
                        } else {
                            Text::tr("commands.effect.clear.specific.success.multiple", vec![ename, Text::lit(targets.len().to_string())])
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
                let mut applied = 0usize;
                for t in &targets {
                    if let Some(p) = g.players.get_mut(&t.eid) {
                        let before: Option<(u8, i32)> = p
                            .vitals
                            .effects
                            .list
                            .iter()
                            .find(|e| e.effect_id == def.id)
                            .map(|e| (e.amplifier, e.duration_ticks));
                        if instant {
                            // Vanilla `addEffect`: instantaneous effects apply on the next entity tick.
                            p.vitals.effects.add(def.id, amp, duration);
                        } else {
                            p.vitals.apply_status_effect(def.id, amp, duration);
                        }
                        let after: Option<(u8, i32)> = p
                            .vitals
                            .effects
                            .list
                            .iter()
                            .find(|e| e.effect_id == def.id)
                            .map(|e| (e.amplifier, e.duration_ticks));
                        if instant || before != after {
                            applied += 1;
                        }
                        for ev in p.vitals.effects.take_sync_events() {
                            if let crate::combat::EffectSyncEvent::Add { effect_id, amplifier, duration_ticks } = ev {
                                let flags = if rest.get(2) == Some(&"true") { 0x04 } else { 0x06 };
                                let _ = p.tx.try_send(encode_update_mob_effect(t.eid, effect_id, amplifier, duration_ticks, flags, comp));
                            }
                        }
                        if p.vitals.dirty_health {
                            let _ = p.tx.try_send(encode_set_health(p.vitals.health, p.vitals.food, p.vitals.saturation, comp));
                            p.vitals.dirty_health = false;
                        }
                    } else if let Some(m) = g.mobs.iter_mut().find(|m| m.entity_id == t.eid) {
                        // Mobs: only instant health/damage are modelled for now.
                        match en {
                            "instant_health" => m.health = (m.health + (4 << amp.min(4)) as f32).min(m.def().max_health),
                            "instant_damage" => m.health -= (6 << amp.min(4)) as f32,
                            _ => {}
                        }
                        applied += 1;
                    }
                }
                if applied == 0 {
                    self.cmd_failure(g, src_eid, Text::tr("commands.effect.give.failed", vec![]));
                    return;
                }
                let ename = Text::tr(format!("effect.minecraft.{}", def.name), vec![]);
                let secs = Text::lit((duration / 20).to_string());
                let msg = if targets.len() == 1 {
                    Text::tr("commands.effect.give.success.single", vec![ename, targets[0].display_name(), secs])
                } else {
                    Text::tr("commands.effect.give.success.multiple", vec![ename, Text::lit(targets.len().to_string()), secs])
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
            self.cmd_success(g, src_eid, Text::tr(format!("commands.experience.query.{unit}"), vec![name, Text::lit(v.to_string())]), false);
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
        let who = if targets.len() == 1 { targets[0].display_name() } else { Text::lit(targets.len().to_string()) };
        self.cmd_success(g, src_eid, Text::tr(key, vec![Text::lit(amount.to_string()), who]), true);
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

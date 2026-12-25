//! `/execute` (vanilla `ExecuteCommand`) and `/say`.
//!
//! Each modifier maps the current list of execution contexts (`CommandSourceStack`s); `run`
//! executes the sub-command once per context with that context installed as the source.
//! Feedback always goes to the original player, as in vanilla.

use atomic_protocol::packets::*;
use atomic_protocol::text::Text;
use atomic_protocol::types::BlockPos;
use atomic_world::section::SectionInterner;
use atomic_world::Dimension;

use super::args::{parse_block_pos, parse_vec3, Source};
use super::cmd_world::BlockPredicate;
use super::commands::syntax_error;
use super::entity_nbt::entity_nbt;
use super::nbt::{parse_path, parse_snbt_compound, path_get, Tag};
use super::selector::{EntityKind, Selector};
use crate::tenant::{TenantInner, TenantRuntime};

/// `minecraft:chat_type` registry index of `say_command`.
const CHAT_TYPE_SAY: i32 = 4;

impl TenantRuntime {
    fn entities_for(&self, g: &TenantInner, ctx: &Source, tok: &str) -> Result<Vec<super::selector::EntityView>, Text> {
        let sel = Selector::parse(tok)?;
        let seed = g.meta.world_age as u64 ^ 0xA5A5_5A5A;
        let nbt_ok = |e: &super::selector::EntityView, snbt: &str| -> bool {
            match parse_snbt_compound(snbt) {
                Ok(want) => Tag::Compound(want).matches_partial(&Tag::Compound(entity_nbt(g, e))),
                Err(_) => false,
            }
        };
        Ok(sel.resolve(g, ctx, &nbt_ok, seed))
    }

    pub fn vanilla_execute_command(
        &self,
        g: &mut TenantInner,
        src_eid: i32,
        line: &str,
        root: &str,
        a: &[&str],
        interner: &SectionInterner,
    ) -> bool {
        match root {
            "execute" => self.cmd_execute(g, src_eid, line, a, interner),
            "say" => {
                let src = self.player_source(g, src_eid);
                self.cmd_say(g, &src, &a.join(" "));
            }
            _ => return false,
        }
        true
    }

    fn cmd_say(&self, g: &mut TenantInner, src: &Source, msg: &str) {
        // Sender display name: executing entity (player name / custom name / type), else "Server".
        let name = match src.entity {
            Some(eid) => g
                .entity_views()
                .into_iter()
                .find(|e| e.eid == eid)
                .map(|e| e.display_name())
                .unwrap_or_else(|| Text::lit("Server")),
            None => Text::lit("Server"),
        };
        let pkt = encode_disguised_chat(&Text::lit(msg), CHAT_TYPE_SAY, &name, self.compression);
        for p in g.players.values() {
            let _ = p.tx.try_send(pkt.clone());
        }
    }

    fn cmd_execute(&self, g: &mut TenantInner, src_eid: i32, line: &str, a: &[&str], interner: &SectionInterner) {
        let fail_syntax = |rt: &Self, g: &mut TenantInner, key: &str| {
            rt.cmd_failure(g, src_eid, syntax_error(Text::tr(key, vec![]), line, line.len()))
        };
        let mut ctxs: Vec<Source> = vec![self.player_source(g, src_eid)];
        let mut i = 0usize;
        let mut last_condition: Option<bool> = None;
        while i < a.len() {
            match a[i] {
                "run" => {
                    let sub = a[i + 1..].join(" ");
                    if sub.is_empty() {
                        fail_syntax(self, g, "command.unknown.command");
                        return;
                    }
                    let saved = (g.exec_source, g.quiet);
                    // Only a source that was not forked hears about failures.
                    g.quiet |= a[..i].iter().any(|w| matches!(*w, "as" | "at" | "if" | "unless" | "on" | "summon"));
                    for ctx in ctxs {
                        g.exec_source = Some(ctx);
                        if !self.vanilla_command(g, src_eid, &sub, interner) {
                            g.quiet = saved.1;
                            let cursor = line.len().saturating_sub(sub.len());
                            self.cmd_failure(g, src_eid, syntax_error(Text::tr("command.unknown.command", vec![]), line, cursor));
                            break;
                        }
                    }
                    (g.exec_source, g.quiet) = saved;
                    return;
                }
                "as" | "at" => {
                    let Some(tok) = a.get(i + 1) else {
                        fail_syntax(self, g, "command.unknown.command");
                        return;
                    };
                    let mut next = Vec::new();
                    for ctx in &ctxs {
                        let ents = match self.entities_for(g, ctx, tok) {
                            Ok(e) => e,
                            Err(e) => {
                                self.cmd_failure(g, src_eid, syntax_error(e, line, line.len()));
                                return;
                            }
                        };
                        for e in ents {
                            let mut c = *ctx;
                            if a[i] == "as" {
                                c.entity = Some(e.eid);
                                c.eye_height = e.height * 0.85;
                            } else {
                                c.pos = e.pos;
                                c.dim = e.dim;
                                if e.kind == EntityKind::Player {
                                    if let Some(p) = g.players.get(&e.eid) {
                                        c.rot = (p.yaw, p.pitch);
                                    }
                                }
                            }
                            next.push(c);
                        }
                    }
                    ctxs = next;
                    i += 2;
                }
                "in" => {
                    let Some(d) = a.get(i + 1).and_then(|n| Dimension::from_name(n)) else {
                        self.cmd_failure(g, src_eid, Text::tr("argument.dimension.invalid", vec![Text::lit(a.get(i + 1).copied().unwrap_or(""))]));
                        return;
                    };
                    for c in &mut ctxs {
                        c.dim = d;
                    }
                    i += 2;
                }
                "positioned" => {
                    if a.get(i + 1) == Some(&"as") {
                        let Some(tok) = a.get(i + 2) else {
                            fail_syntax(self, g, "command.unknown.command");
                            return;
                        };
                        let mut next = Vec::new();
                        for ctx in &ctxs {
                            match self.entities_for(g, ctx, tok) {
                                Ok(ents) => next.extend(ents.into_iter().map(|e| Source { pos: e.pos, ..*ctx })),
                                Err(e) => {
                                    self.cmd_failure(g, src_eid, syntax_error(e, line, line.len()));
                                    return;
                                }
                            }
                        }
                        ctxs = next;
                        i += 3;
                    } else {
                        if a.len() < i + 4 {
                            fail_syntax(self, g, "argument.pos3d.incomplete");
                            return;
                        }
                        let mut next = Vec::new();
                        for ctx in &ctxs {
                            match parse_vec3(&a[i + 1..i + 4], ctx, true) {
                                Some(p) => next.push(Source { pos: p, ..*ctx }),
                                None => {
                                    fail_syntax(self, g, "argument.pos3d.incomplete");
                                    return;
                                }
                            }
                        }
                        ctxs = next;
                        i += 4;
                    }
                }
                "rotated" => {
                    if a.get(i + 1) == Some(&"as") {
                        let Some(tok) = a.get(i + 2) else {
                            fail_syntax(self, g, "command.unknown.command");
                            return;
                        };
                        let mut next = Vec::new();
                        for ctx in &ctxs {
                            if let Ok(ents) = self.entities_for(g, ctx, tok) {
                                for e in ents {
                                    let rot = g.players.get(&e.eid).map(|p| (p.yaw, p.pitch)).unwrap_or((0.0, 0.0));
                                    next.push(Source { rot, ..*ctx });
                                }
                            }
                        }
                        ctxs = next;
                        i += 3;
                    } else {
                        let (Some(y), Some(p)) = (a.get(i + 1), a.get(i + 2)) else {
                            fail_syntax(self, g, "argument.rotation.incomplete");
                            return;
                        };
                        for c in &mut ctxs {
                            let parse = |s: &str, base: f32| -> f32 {
                                match s.strip_prefix('~') {
                                    Some(r) => base + r.parse::<f32>().unwrap_or(0.0),
                                    None => s.parse::<f32>().unwrap_or(base),
                                }
                            };
                            c.rot = (parse(y, c.rot.0), parse(p, c.rot.1));
                        }
                        i += 3;
                    }
                }
                "align" => {
                    let axes = a.get(i + 1).copied().unwrap_or("");
                    for c in &mut ctxs {
                        if axes.contains('x') {
                            c.pos.0 = c.pos.0.floor();
                        }
                        if axes.contains('y') {
                            c.pos.1 = c.pos.1.floor();
                        }
                        if axes.contains('z') {
                            c.pos.2 = c.pos.2.floor();
                        }
                    }
                    i += 2;
                }
                "anchored" => {
                    let eyes = a.get(i + 1) == Some(&"eyes");
                    for c in &mut ctxs {
                        if !eyes {
                            c.eye_height = 0.0;
                        }
                    }
                    i += 2;
                }
                cond @ ("if" | "unless") => {
                    let want = cond == "if";
                    let (consumed, results): (usize, Vec<bool>) = match a.get(i + 1).copied() {
                        Some("block") => {
                            if a.len() < i + 6 {
                                fail_syntax(self, g, "command.unknown.command");
                                return;
                            }
                            let pred = match BlockPredicate::parse(a[i + 5]) {
                                Ok(p) => p,
                                Err(e) => {
                                    self.cmd_failure(g, src_eid, syntax_error(e, line, line.len()));
                                    return;
                                }
                            };
                            let r = ctxs
                                .iter()
                                .map(|c| {
                                    parse_block_pos(&a[i + 2..i + 5], c).is_some_and(|(x, y, z)| {
                                        pred.test(g.world_for(c.dim).map(|w| w.get_block(BlockPos::new(x, y, z))).unwrap_or(0))
                                    })
                                })
                                .collect();
                            (6, r)
                        }
                        Some("entity") => {
                            let Some(tok) = a.get(i + 2) else {
                                fail_syntax(self, g, "command.unknown.command");
                                return;
                            };
                            let mut r = Vec::new();
                            for c in &ctxs {
                                match self.entities_for(g, c, tok) {
                                    Ok(e) => r.push(!e.is_empty()),
                                    Err(e) => {
                                        self.cmd_failure(g, src_eid, syntax_error(e, line, line.len()));
                                        return;
                                    }
                                }
                            }
                            (3, r)
                        }
                        Some("dimension") => {
                            let d = a.get(i + 2).and_then(|n| Dimension::from_name(n));
                            (3, ctxs.iter().map(|c| Some(c.dim) == d).collect())
                        }
                        Some("loaded") => (5, ctxs.iter().map(|_| true).collect()),
                        Some("data") => match a.get(i + 2).copied() {
                            Some("entity") => {
                                let (Some(tok), Some(path_s)) = (a.get(i + 3), a.get(i + 4)) else {
                                    fail_syntax(self, g, "command.unknown.command");
                                    return;
                                };
                                let path = parse_path(path_s).unwrap_or_default();
                                let mut r = Vec::new();
                                for c in &ctxs {
                                    let ents = self.entities_for(g, c, tok).unwrap_or_default();
                                    r.push(ents.first().is_some_and(|e| {
                                        !path_get(&Tag::Compound(entity_nbt(g, e)), &path).is_empty()
                                    }));
                                }
                                (5, r)
                            }
                            Some("block") => {
                                if a.len() < i + 7 {
                                    fail_syntax(self, g, "command.unknown.command");
                                    return;
                                }
                                let path = parse_path(a[i + 6]).unwrap_or_default();
                                let r = ctxs
                                    .iter()
                                    .map(|c| {
                                        parse_block_pos(&a[i + 3..i + 6], c).is_some_and(|(x, y, z)| {
                                            super::entity_nbt::be_nbt(g, c.dim, BlockPos::new(x, y, z)).is_some_and(|nbt| {
                                                !path_get(&Tag::Compound(nbt), &path).is_empty()
                                            })
                                        })
                                    })
                                    .collect();
                                (7, r)
                            }
                            _ => {
                                fail_syntax(self, g, "command.unknown.command");
                                return;
                            }
                        },
                        _ => {
                            // score / blocks / predicate / items / function: not supported yet.
                            fail_syntax(self, g, "command.unknown.command");
                            return;
                        }
                    };
                    let mut next = Vec::new();
                    for (c, r) in ctxs.into_iter().zip(results) {
                        if r == want {
                            next.push(c);
                        }
                    }
                    ctxs = next;
                    last_condition = Some(!ctxs.is_empty());
                    i += consumed;
                }
                _ => {
                    fail_syntax(self, g, "command.unknown.command");
                    return;
                }
            }
        }
        // No `run`: report the trailing condition (vanilla conditional feedback).
        match last_condition {
            Some(true) => {
                let n = ctxs.len();
                let msg = if n == 1 {
                    Text::tr("commands.execute.conditional.pass", vec![])
                } else {
                    Text::tr("commands.execute.conditional.pass_count", vec![Text::lit(n.to_string())])
                };
                self.cmd_success(g, src_eid, msg, false);
            }
            Some(false) => self.cmd_failure(g, src_eid, Text::tr("commands.execute.conditional.fail", vec![])),
            None => fail_syntax(self, g, "command.unknown.command"),
        }
    }
}

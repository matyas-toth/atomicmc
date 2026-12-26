//! Vanilla-faithful command implementations (feedback via translatable components).
//!
//! Each handler mirrors the corresponding `net.minecraft.server.commands.*` class of 1.21.8:
//! same arguments, same state changes, same `commands.*` translation keys, same
//! `sendSuccess(..., broadcastToAdmins)` semantics. Every tenant is its own "server", so command
//! effects never leak across tenants.

use atomic_protocol::packets::*;
use atomic_protocol::text::Text;

use super::gamerules::{rule, GameRules, RULES};
use super::tick_rate::parse_time_argument;
use crate::tenant::{TenantInner, TenantRuntime};

/// Split a command line into vanilla-ish tokens, keeping `[...]`, `{...}` and quoted strings whole.
pub fn tokenize(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut depth: i32 = 0;
    let mut quote: Option<char> = None;
    let mut escape = false;
    for c in line.trim().chars() {
        if let Some(q) = quote {
            cur.push(c);
            if escape {
                escape = false;
            } else if c == '\\' {
                escape = true;
            } else if c == q {
                quote = None;
            }
            continue;
        }
        match c {
            '"' | '\'' => {
                quote = Some(c);
                cur.push(c);
            }
            '[' | '{' => {
                depth += 1;
                cur.push(c);
            }
            ']' | '}' => {
                depth -= 1;
                cur.push(c);
            }
            ' ' if depth <= 0 => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            _ => cur.push(c),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// Difficulty helpers mirroring `net.minecraft.world.Difficulty`.
pub fn difficulty_key(d: u8) -> &'static str {
    match d {
        0 => "peaceful",
        1 => "easy",
        2 => "normal",
        _ => "hard",
    }
}

pub fn difficulty_from_key(s: &str) -> Option<u8> {
    match s {
        "peaceful" => Some(0),
        "easy" => Some(1),
        "normal" => Some(2),
        "hard" => Some(3),
        _ => None,
    }
}

fn difficulty_display(d: u8) -> Text {
    Text::tr(format!("options.difficulty.{}", difficulty_key(d)), vec![])
}

#[inline]
fn int(v: impl atomic_protocol::text::Arg) -> Text {
    v.text()
}

/// `sendFailure`: what went wrong, in red.
pub fn in_red(msg: Text) -> Text {
    match msg {
        Text::Concat(l) => Text::Concat(l),
        t => Text::Concat(vec![t]),
    }
    .color("red")
}

/// The vanilla parse-failure message: `<raw message>\n<…input context><--[HERE]`.
pub fn syntax_error(raw: Text, input: &str, cursor: usize) -> Text {
    let min = cursor.min(input.len());
    let mut ctx: Vec<Text> = Vec::new();
    if min > 10 {
        ctx.push(Text::lit("..."));
    }
    if min > 0 {
        ctx.push(Text::lit(&input[min.saturating_sub(10)..min]));
    }
    if min < input.len() {
        ctx.push(Text::lit(&input[min..]).color("red").flag("underlined"));
    }
    ctx.push(Text::tr("command.context.here", vec![]).color("red").flag("italic"));
    Text::Concat(vec![raw, Text::lit("\n"), Text::Concat(ctx).color("gray").suggest(&format!("/{input}"))])
}

impl TenantRuntime {
    /// `CommandSourceStack.sendSuccess(message, broadcastToAdmins)` for a player source.
    pub fn cmd_success(&self, g: &mut TenantInner, src: i32, msg: Text, broadcast: bool) {
        let comp = self.compression;
        g.outcome = (true, g.result.take().unwrap_or(1));
        if src == super::command_blocks::BLOCK {
            return self.block_hears(g, msg, false, broadcast);
        }
        let feedback = g.gamerules.get_bool(rule::SEND_COMMAND_FEEDBACK);
        if !feedback {
            return;
        }
        if let Some(p) = g.players.get(&src) {
            let _ = p.tx.try_send(encode_system_chat_text(&msg, false, comp));
        }
        if broadcast && g.players.len() > 1 {
            let name = g.entity_views().into_iter().find(|e| e.eid == src).map_or(Text::lit(""), |e| e.display_name());
            let admin = Text::tr("chat.type.admin", vec![name, msg]).color("gray").flag("italic");
            let pkt = encode_system_chat_text(&admin, false, comp);
            for (eid, p) in g.players.iter() {
                if *eid != src && g.is_op(&p.username) {
                    let _ = p.tx.try_send(pkt.clone());
                }
            }
        }
    }

    /// `CommandSourceStack.sendFailure(message)`.
    pub fn cmd_failure(&self, g: &mut TenantInner, src: i32, msg: Text) {
        if g.quiet {
            return;
        }
        if src == super::command_blocks::BLOCK {
            return self.block_hears(g, msg, true, false);
        }
        if let Some(p) = g.players.get(&src) {
            let msg = in_red(msg);
            let _ = p.tx.try_send(encode_system_chat_text(&msg, false, self.compression));
        }
    }

    fn unknown_or_incomplete(&self, g: &mut TenantInner, src: i32, line: &str, cursor: usize) {
        let msg = syntax_error(Text::tr("command.unknown.command", vec![]), line, cursor);
        self.cmd_failure(g, src, msg);
    }

    fn broadcast_ticking_state(&self, g: &TenantInner) {
        let pkt = encode_ticking_state(g.tick_rate.tickrate, g.tick_rate.frozen, self.compression);
        for p in g.players.values() {
            let _ = p.tx.try_send(pkt.clone());
        }
    }

    fn broadcast_ticking_step(&self, g: &TenantInner) {
        let pkt = encode_ticking_step(g.tick_rate.frozen_ticks_to_run, self.compression);
        for p in g.players.values() {
            let _ = p.tx.try_send(pkt.clone());
        }
    }

    fn sync_time(&self, g: &TenantInner) {
        let daylight = g.gamerules.get_bool(rule::DO_DAYLIGHT_CYCLE);
        let pkt = encode_update_time(g.meta.world_age, g.meta.time_of_day, daylight, self.compression);
        for p in g.players.values() {
            let _ = p.tx.try_send(pkt.clone());
        }
    }

    /// Try to execute `line` as a vanilla command. Returns `false` if the root literal is not one
    /// of the vanilla commands handled here (caller falls back to legacy handlers).
    pub fn vanilla_command(
        &self,
        g: &mut TenantInner,
        src: i32,
        line: &str,
        interner: &atomic_world::section::SectionInterner,
    ) -> bool {
        let toks = tokenize(line);
        let Some(root) = toks.first().map(|r| r.strip_prefix("minecraft:").unwrap_or(r)) else {
            return false;
        };
        let args: Vec<&str> = toks.iter().skip(1).map(String::as_str).collect();
        // Commands of permission level 0; the rest does not exist for others than operators.
        let open = matches!(root, "list" | "me" | "msg" | "tell" | "w" | "teammsg" | "tm" | "trigger" | "random" | "help");
        let allowed = match src {
            super::command_blocks::BLOCK => Self::block_may(root),
            _ => g.players.get(&src).is_some_and(|p| g.is_op(&p.username)),
        };
        if !open && !allowed {
            return false;
        }
        match root {
            "loot" => self.cmd_loot(g, src, line, &args, interner),
            "tick" => self.cmd_tick(g, src, line, &args),
            "time" => self.cmd_time(g, src, line, &args),
            "gamerule" => self.cmd_gamerule(g, src, line, &args),
            "difficulty" => self.cmd_difficulty(g, src, line, &args),
            "weather" => self.cmd_weather(g, src, line, &args),
            "data" | "summon" => return self.vanilla_data_command(g, src, line, root, &args, interner),
            "setblock" | "fill" | "clone" => return self.vanilla_world_command(g, src, line, root, &args, interner),
            "give" => return self.vanilla_item_command(g, src, line, root, &args, interner),
            "execute" | "say" => return self.vanilla_execute_command(g, src, line, root, &args, interner),
            "attribute" | "damage" | "scoreboard" => return self.vanilla_misc_command(g, src, line, root, &args, interner),
            _ if self.more_command(g, src, line, root, &args, interner) => {}
            _ if self.admin_command(g, src, line, root, &args, interner) => {}
            _ if self.place_command(g, src, line, root, &args, interner) => {}
            _ => return self.vanilla_entity_command(g, src, line, root, &args, interner),
        }
        true
    }

    fn cmd_tick(&self, g: &mut TenantInner, src: i32, line: &str, a: &[&str]) {
        match a {
            ["query"] => {
                let tr = &g.tick_rate;
                let rate_s = format!("{:.1}", tr.tickrate);
                // Per-tenant tick time is not separately sampled; report the target budget.
                let mspt = format!("{:.1}", 0.0f32);
                let target = format!("{:.1}", tr.milliseconds_per_tick());
                let mut msgs = Vec::new();
                if tr.is_sprinting() {
                    msgs.push(Text::tr("commands.tick.status.sprinting", vec![]));
                    msgs.push(Text::tr("commands.tick.query.rate.sprinting", vec![int(&rate_s), int(&mspt)]));
                } else {
                    let status = if tr.frozen { "commands.tick.status.frozen" } else { "commands.tick.status.running" };
                    msgs.push(Text::tr(status, vec![]));
                    msgs.push(Text::tr(
                        "commands.tick.query.rate.running",
                        vec![int(&rate_s), int(&mspt), int(&target)],
                    ));
                }
                msgs.push(Text::tr(
                    "commands.tick.query.percentiles",
                    vec![int("0.0"), int("0.0"), int("0.0"), int(100)],
                ));
                for m in msgs {
                    self.cmd_success(g, src, m, false);
                }
            }
            ["rate", r] => match r.parse::<f32>() {
                Ok(rate) if (1.0..=10000.0).contains(&rate) => {
                    g.tick_rate.set_tick_rate(rate);
                    self.broadcast_ticking_state(g);
                    self.cmd_success(g, src, Text::tr("commands.tick.rate.success", vec![int(format!("{rate:.1}"))]), true);
                }
                _ => self.unknown_or_incomplete(g, src, line, line.len()),
            },
            ["step"] => self.tick_step(g, src, 1),
            ["step", "stop"] => {
                if g.tick_rate.stop_stepping() {
                    self.broadcast_ticking_step(g);
                    self.cmd_success(g, src, Text::tr("commands.tick.step.stop.success", vec![]), true);
                } else {
                    self.cmd_failure(g, src, Text::tr("commands.tick.step.stop.fail", vec![]));
                }
            }
            ["step", t] => match parse_time_argument(t, 1) {
                Some(n) => self.tick_step(g, src, n),
                None => self.unknown_or_incomplete(g, src, line, line.len()),
            },
            ["sprint", "stop"] => {
                if g.tick_rate.stop_sprinting().is_some() {
                    self.broadcast_ticking_state(g);
                    self.cmd_success(g, src, Text::tr("commands.tick.sprint.stop.success", vec![]), true);
                } else {
                    self.cmd_failure(g, src, Text::tr("commands.tick.sprint.stop.fail", vec![]));
                }
            }
            ["sprint", t] => match parse_time_argument(t, 1) {
                Some(n) => {
                    if g.tick_rate.request_sprint(n as i64) {
                        self.cmd_success(g, src, Text::tr("commands.tick.sprint.stop.success", vec![]), true);
                    }
                    self.broadcast_ticking_state(g);
                    self.cmd_success(g, src, Text::tr("commands.tick.status.sprinting", vec![]), true);
                }
                None => self.unknown_or_incomplete(g, src, line, line.len()),
            },
            ["freeze"] | ["unfreeze"] => {
                let frozen = a[0] == "freeze";
                if frozen {
                    if g.tick_rate.is_sprinting() {
                        g.tick_rate.stop_sprinting();
                    }
                    if g.tick_rate.is_stepping_forward() {
                        g.tick_rate.stop_stepping();
                        self.broadcast_ticking_step(g);
                    }
                }
                g.tick_rate.frozen = frozen;
                self.broadcast_ticking_state(g);
                let key = if frozen { "commands.tick.status.frozen" } else { "commands.tick.status.running" };
                self.cmd_success(g, src, Text::tr(key, vec![]), true);
            }
            _ => self.unknown_or_incomplete(g, src, line, line.len()),
        }
    }

    fn tick_step(&self, g: &mut TenantInner, src: i32, n: i32) {
        if g.tick_rate.step_game_if_paused(n) {
            self.broadcast_ticking_step(g);
            self.cmd_success(g, src, Text::tr("commands.tick.step.success", vec![int(n)]), true);
        } else {
            self.cmd_failure(g, src, Text::tr("commands.tick.step.fail", vec![]));
        }
    }

    fn cmd_time(&self, g: &mut TenantInner, src: i32, line: &str, a: &[&str]) {
        let day_time = |g: &TenantInner| g.meta.time_of_day.rem_euclid(24_000) as i32;
        match a {
            ["query", what] => {
                let v: Option<i64> = match *what {
                    "daytime" => Some(day_time(g) as i64),
                    "gametime" => Some(g.meta.world_age % 2_147_483_647),
                    "day" => Some((g.meta.time_of_day / 24_000) % 2_147_483_647),
                    _ => None,
                };
                match v {
                    Some(v) => {
                        g.result = Some(v as i32);
                        self.cmd_success(g, src, Text::tr("commands.time.query", vec![int(v as i32)]), false)
                    }
                    None => self.unknown_or_incomplete(g, src, line, line.len()),
                }
            }
            ["set", t] => {
                let named = match *t {
                    "day" => Some(1000),
                    "noon" => Some(6000),
                    "night" => Some(13000),
                    "midnight" => Some(18000),
                    _ => None,
                };
                match named.or_else(|| parse_time_argument(t, 0)) {
                    Some(v) => {
                        g.meta.time_of_day = v as i64;
                        self.sync_time(g);
                        g.result = Some(day_time(g));
                        self.cmd_success(g, src, Text::tr("commands.time.set", vec![int(v)]), true);
                    }
                    None => self.unknown_or_incomplete(g, src, line, line.len()),
                }
            }
            ["add", t] => match parse_time_argument(t, 0) {
                Some(v) => {
                    g.meta.time_of_day += v as i64;
                    self.sync_time(g);
                    let dt = day_time(g);
                    g.result = Some(dt);
                    self.cmd_success(g, src, Text::tr("commands.time.set", vec![int(dt)]), true);
                }
                None => self.unknown_or_incomplete(g, src, line, line.len()),
            },
            _ => self.unknown_or_incomplete(g, src, line, line.len()),
        }
    }

    fn cmd_gamerule(&self, g: &mut TenantInner, src: i32, line: &str, a: &[&str]) {
        let Some(idx) = a.first().and_then(|n| GameRules::index_of(n)) else {
            self.unknown_or_incomplete(g, src, line, line.len());
            return;
        };
        let name = RULES[idx].0;
        match a {
            [_] => {
                let v = g.gamerules.display(idx);
                g.result = Some(v.parse().unwrap_or((v == "true") as i32));
                self.cmd_success(g, src, Text::tr("commands.gamerule.query", vec![Text::lit(name), Text::lit(v)]), false);
            }
            [_, raw] => {
                if g.gamerules.set_from_str(idx, raw).is_err() {
                    self.unknown_or_incomplete(g, src, line, line.len());
                    return;
                }
                let on = g.gamerules.get_bool(idx);
                let comp = self.compression;
                for p in g.players.values() {
                    let _ = p.tx.try_send(match RULES[idx].0 {
                        "doImmediateRespawn" => encode_game_event(11, on as u8 as f32, comp),
                        "doLimitedCrafting" => encode_game_event(12, on as u8 as f32, comp),
                        "reducedDebugInfo" => encode_entity_event(p.entity_id, if on { 22 } else { 23 }, comp),
                        _ => break,
                    });
                }
                if idx == rule::DO_DAYLIGHT_CYCLE {
                    self.sync_time(g);
                }
                let v = g.gamerules.display(idx);
                g.result = Some(v.parse().unwrap_or((v == "true") as i32));
                self.cmd_success(g, src, Text::tr("commands.gamerule.set", vec![Text::lit(name), Text::lit(v)]), true);
            }
            _ => self.unknown_or_incomplete(g, src, line, line.len()),
        }
    }

    fn cmd_difficulty(&self, g: &mut TenantInner, src: i32, line: &str, a: &[&str]) {
        match a {
            [] => {
                let d = g.settings.difficulty;
                g.result = Some(d as i32);
                self.cmd_success(g, src, Text::tr("commands.difficulty.query", vec![difficulty_display(d)]), false);
            }
            [k] => match difficulty_from_key(k) {
                Some(d) if d == g.settings.difficulty => {
                    self.cmd_failure(g, src, Text::tr("commands.difficulty.failure", vec![Text::lit(*k)]));
                }
                Some(d) => {
                    g.settings.difficulty = d;
                    let pkt = encode_change_difficulty(d, false, self.compression);
                    for p in g.players.values() {
                        let _ = p.tx.try_send(pkt.clone());
                    }
                    g.result = Some(0);
                    self.cmd_success(g, src, Text::tr("commands.difficulty.success", vec![difficulty_display(d)]), true);
                }
                None => self.unknown_or_incomplete(g, src, line, line.len()),
            },
            _ => self.unknown_or_incomplete(g, src, line, line.len()),
        }
    }

    fn cmd_weather(&self, g: &mut TenantInner, src: i32, line: &str, a: &[&str]) {
        use super::weather::{RAIN_DELAY, RAIN_DURATION, THUNDER_DURATION};
        let time = a.get(1).map(|t| parse_time_argument(t, 1));
        let (Some(kind), None | Some(Some(_))) = (a.first(), time) else {
            self.unknown_or_incomplete(g, src, line, line.len());
            return;
        };
        let time = time.flatten();
        let (range, key) = match *kind {
            "clear" => (RAIN_DELAY, "commands.weather.set.clear"),
            "rain" => (RAIN_DURATION, "commands.weather.set.rain"),
            _ => (THUNDER_DURATION, "commands.weather.set.thunder"),
        };
        let lasts = time.unwrap_or_else(|| g.sample(range));
        let clear = *kind == "clear";
        g.state.weather.set(if clear { lasts } else { 0 }, if clear { 0 } else { lasts }, !clear, *kind == "thunder");
        g.survival_dirty = true;
        g.result = Some(time.unwrap_or(-1));
        self.cmd_success(g, src, Text::tr(key, vec![]), true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokenizer_keeps_brackets() {
        let t = tokenize("kill @e[type=!player, distance=..28] {a:1, b:\"x y\"}");
        assert_eq!(t, vec!["kill", "@e[type=!player, distance=..28]", "{a:1, b:\"x y\"}"]);
    }

    #[test]
    fn syntax_error_context() {
        let t = syntax_error(Text::tr("command.unknown.command", vec![]), "foo bar", 7);
        assert_eq!(t.to_plain(), "command.unknown.command\nfoo barcommand.context.here");
    }
}

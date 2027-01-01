//! Smaller vanilla commands: `/random`, `/tag`, `/team`, `/bossbar`, `/worldborder`, `/title`,
//! `/tellraw`, messaging, sounds, particles, spawn points, player lists and access lists.

use super::args::{parse_block_pos, parse_vec3, RangeI, Source};
use super::cmd_entity::Want;
use super::commands::syntax_error;
use super::nbt::{parse_snbt, to_snbt, Tag};
use super::resolve;
use super::respawn::RespawnConfig;
use super::selector::{EntityKind, EntityView};
use super::server_state::{component, fastutil_order, location_order, now_ms, BossBar, Comp, Team, BAR_COLORS, BAR_STYLES, COLLISION, FORMATS, MAX_BORDER, VISIBILITY};
use crate::panel::{BanEntry, OpEntry};
use crate::whitelist;
use crate::tenant::{TenantInner, TenantRuntime};
use atomic_protocol::ids::play_cb;
use atomic_protocol::packets::*;
use atomic_protocol::text::Text;
use atomic_protocol::types::{build_packet, BlockPos, PacketWriter};
use atomic_world::section::SectionInterner;
use atomic_world::worldgen::random::RandomSource;
use atomic_world::{blocks, ChunkPos};
use uuid::Uuid;

const SOUND_SOURCES: [&str; 11] = ["master", "music", "record", "weather", "block", "hostile", "neutral", "player", "ambient", "voice", "ui"];

/// Parse failure (`None`), or a finished command.
type Done = Option<()>;

fn n(v: impl atomic_protocol::text::Arg) -> Text {
    v.text()
}

fn id(s: &str) -> String {
    if s.contains(':') { s.to_string() } else { format!("minecraft:{s}") }
}

/// `ComponentUtils.formatList`
pub fn format_list(items: Vec<Text>) -> Text {
    if items.len() == 1 {
        return items.into_iter().next().unwrap();
    }
    let mut out = Vec::new();
    for (i, t) in items.into_iter().enumerate() {
        if i > 0 {
            out.push(Text::lit(", ").color("gray"));
        }
        out.push(t);
    }
    Text::Concat(out)
}

fn sorted(mut names: Vec<String>) -> Text {
    names.sort();
    format_list(names.into_iter().map(|n| Text::lit(n).color("green")).collect())
}

struct Cmd<'a> {
    rt: &'a TenantRuntime,
    g: &'a mut TenantInner,
    eid: i32,
    src: Source,
    line: &'a str,
    /// Why it did not work, when the line itself was fine.
    why: Option<Text>,
}

impl Cmd<'_> {
    fn ok(&mut self, key: &str, args: Vec<Text>, all: bool) -> Done {
        self.rt.cmd_success(self.g, self.eid, Text::tr(key, args), all);
        Some(())
    }

    fn fail(&mut self, key: &str, args: Vec<Text>) -> Done {
        self.rt.cmd_failure(self.g, self.eid, Text::tr(key, args));
        Some(())
    }

    /// `.single` with the name or `.multiple` with the count.
    fn counted(&mut self, key: &str, mut args: Vec<Text>, l: &[EntityView], all: bool) -> Done {
        let (kind, last) = if let [one] = l { ("single", one.display_name()) } else { ("multiple", n(l.len())) };
        args.push(last);
        self.g.result = self.g.result.or(Some(l.len() as i32));
        self.ok(&format!("{key}.{kind}"), args, all)
    }

    fn targets(&mut self, tok: &str, want: Want) -> Option<Vec<EntityView>> {
        self.rt.resolve_targets(self.g, self.eid, &self.src, tok, want, self.line)
    }

    /// Players of a selector; `Err` when a failure was reported.
    fn players(&mut self, tok: &str) -> Result<Vec<EntityView>, ()> {
        self.targets(tok, Want::Players).ok_or(())
    }

    fn send(&self, eid: i32, p: &bytes::Bytes) {
        if let Some(pl) = self.g.players.get(&eid) {
            let _ = pl.tx.try_send(p.clone());
        }
    }

    fn all(&self, p: bytes::Bytes) {
        for pl in self.g.players.values() {
            let _ = pl.tx.try_send(p.clone());
        }
    }

    fn comp(&self) -> Option<usize> {
        self.rt.compression()
    }

    fn me(&self) -> Text {
        self.src
            .entity
            .and_then(|e| self.g.entity_view(e))
            .map_or_else(|| super::command_blocks::speaker_name(self.g), |v| v.display_name())
    }

    fn random(&mut self, a: &[&str]) -> Done {
        match a {
            [kind @ ("value" | "roll"), range, rest @ ..] if rest.len() < 2 => {
                let r = RangeI::parse(range)?;
                let (lo, hi) = (r.min.unwrap_or(i32::MIN as i64), r.max.unwrap_or(i32::MAX as i64));
                if hi == lo {
                    return self.fail("commands.random.error.range_too_small", vec![]);
                }
                if hi - lo >= 2_147_483_647 {
                    return self.fail("commands.random.error.range_too_large", vec![]);
                }
                let span = (hi - lo + 1) as i32;
                let v = lo as i32
                    + match rest.first() {
                        Some(s) => self.g.worlds.first.loot.with(s, |r| r.next_int(span)),
                        None => self.g.worlds.first.rand_int(span as u32) as i32,
                    };
                self.g.result = Some(v);
                if *kind == "value" {
                    return self.ok("commands.random.sample.success", vec![n(v)], false);
                }
                let msg = Text::tr("commands.random.roll", vec![self.me(), n(v), n(lo), n(hi)]);
                self.all(encode_system_chat_text(&msg, false, self.comp()));
                Some(())
            }
            ["reset", what, rest @ ..] if rest.len() < 4 => {
                let seed: Option<i32> = match rest.first() {
                    Some(s) => Some(s.parse().ok()?),
                    None => None,
                };
                let flag = |i: usize| rest.get(i).map_or(Some(true), |s| s.parse::<bool>().ok());
                let (world, name) = (flag(1)?, flag(2)?);
                let loot = self.g.worlds.first.loot.clone();
                if *what == "*" {
                    if let Some(s) = seed {
                        loot.set_defaults(s, world, name);
                    }
                    let count = loot.clear();
                    return self.ok("commands.random.reset.all.success", vec![n(count)], false);
                }
                loot.reset(what, seed.map(|s| (s, world, name)));
                self.ok("commands.random.reset.success", vec![n(id(what))], false)
            }
            _ => None,
        }
    }

    fn tag(&mut self, a: &[&str]) -> Done {
        let [who, rest @ ..] = a else { return None };
        if !matches!(rest, ["add" | "remove", _] | ["list"]) {
            return None;
        }
        let Some(l) = self.targets(who, Want::Entities) else { return Some(()) };
        if let [op, name] = rest {
            let add = *op == "add";
            let mut changed = 0;
            for t in &l {
                changed += self.rt.change_tag(self.g, t, name, add) as i32;
            }
            if changed == 0 {
                return self.fail(&format!("commands.tag.{op}.failed"), vec![]);
            }
            self.g.result = Some(changed);
            return self.counted(&format!("commands.tag.{op}.success"), vec![Text::lit(*name)], &l, true);
        }
        let mut tags: Vec<String> = l.iter().flat_map(|e| e.tags.clone()).collect();
        tags.sort();
        tags.dedup();
        let count = n(tags.len());
        self.g.result = Some(tags.len() as i32);
        match (&l[..], tags.is_empty()) {
            ([one], true) => self.ok("commands.tag.list.single.empty", vec![one.display_name()], false),
            ([one], false) => self.ok("commands.tag.list.single.success", vec![one.display_name(), count, sorted(tags)], false),
            (_, true) => self.ok("commands.tag.list.multiple.empty", vec![n(l.len())], false),
            _ => self.ok("commands.tag.list.multiple.success", vec![n(l.len()), count, sorted(tags)], false),
        }
    }

    fn spawnpoint(&mut self, a: &[&str]) -> Done {
        let who = a.first().copied().unwrap_or("@s");
        if !matches!(a.len(), 0 | 1 | 4 | 5) {
            return None;
        }
        let pos = if a.len() > 1 {
            parse_block_pos(&a[1..4], &self.src)?
        } else {
            let p = self.src.pos;
            (p.0.floor() as i32, p.1.floor() as i32, p.2.floor() as i32)
        };
        let angle = match a.get(4) {
            Some(s) => self.angle(s)?,
            None => 0.0,
        };
        let Ok(l) = self.players(who) else { return Some(()) };
        let dim = self.src.dim;
        for t in &l {
            if let Some(p) = self.g.players.get_mut(&t.eid) {
                p.respawn = Some(RespawnConfig::new(dim, BlockPos::new(pos.0, pos.1, pos.2), angle, true));
            }
        }
        self.g.survival_dirty = true;
        let args = vec![n(pos.0), n(pos.1), n(pos.2), n(angle), n(dim.registry_name())];
        self.counted("commands.spawnpoint.success", args, &l, true)
    }

    fn angle(&self, s: &str) -> Option<f32> {
        let v = match s.strip_prefix('~') {
            Some("") => self.src.rot.0,
            Some(r) => self.src.rot.0 + r.parse::<f32>().ok()?,
            None => s.parse().ok()?,
        };
        Some(crate::mob::wrap_degrees(v))
    }

    fn setworldspawn(&mut self, a: &[&str]) -> Done {
        if !matches!(a.len(), 0 | 3 | 4) {
            return None;
        }
        let pos = if a.is_empty() {
            let p = self.src.pos;
            (p.0.floor() as i32, p.1.floor() as i32, p.2.floor() as i32)
        } else {
            parse_block_pos(&a[..3], &self.src)?
        };
        let angle = match a.get(3) {
            Some(s) => self.angle(s)?,
            None => 0.0,
        };
        if !self.src.dim.is_overworld() {
            return self.fail("commands.setworldspawn.failure.not_overworld", vec![]);
        }
        let world = self.src.dim.world;
        if world.is_first() {
            self.g.world_spawn = Some((pos.0, pos.1, pos.2, angle));
            self.g.survival_dirty = true;
            self.rt.tell_spawn(self.g, world);
        } else {
            let spot = crate::worlds::config::Spot { yaw: angle, ..crate::worlds::config::Spot::on(BlockPos::new(pos.0, pos.1, pos.2)) };
            if self.rt.change_world(self.g, world, |c| c.spawn = Some(spot)).is_err() {
                return self.fail("commands.setworldspawn.failure.not_overworld", vec![]);
            }
        }
        self.ok("commands.setworldspawn.success", vec![n(pos.0), n(pos.1), n(pos.2), n(angle)], true)
    }

    fn list_players(&mut self, a: &[&str]) -> Done {
        if !matches!(a, [] | ["uuids"]) {
            return None;
        }
        let mut l: Vec<(i32, String, Uuid)> = self.g.players.values().map(|p| (p.entity_id, p.username.clone(), p.uuid)).collect();
        l.sort_by_key(|p| p.0);
        let views = self.g.entity_views();
        let shown = |name: &str| views.iter().find(|v| v.type_name == "player" && v.name.as_deref() == Some(name)).map_or(Text::lit(name), |v| v.display_name());
        let names = l.iter().map(|(_, name, u)| {
            if a.is_empty() { shown(name) } else { Text::tr("commands.list.nameAndId", vec![Text::lit(name.clone()), Text::lit(u.to_string())]) }
        });
        let args = vec![n(l.len()), n(self.g.meta.max_players), format_list(names.collect())];
        self.g.result = Some(l.len() as i32);
        self.ok("commands.list.players", args, false)
    }

    fn message(&mut self, a: &[&str]) -> Done {
        let [who, text @ ..] = a else { return None };
        if text.is_empty() {
            return None;
        }
        let Ok(l) = self.players(who) else { return Some(()) };
        let (msg, me) = (Text::lit(text.join(" ")), self.me());
        for t in &l {
            if self.eid == super::command_blocks::BLOCK {
                // What went out comes back as an answer.
                let out = Text::tr("commands.message.display.outgoing", vec![t.display_name(), msg.clone()]);
                self.rt.block_hears(self.g, out.color("gray").flag("italic"), false, false);
            }
            let out = encode_disguised_chat_to(&msg, 3, &me, Some(&t.display_name()), self.comp());
            self.send(self.eid, &out);
            self.send(t.eid, &encode_disguised_chat(&msg, 2, &me, self.comp()));
        }
        self.g.outcome = (true, l.len() as i32);
        Some(())
    }

    fn team_message(&mut self, a: &[&str]) -> Done {
        if a.is_empty() {
            return None;
        }
        let Some(from) = self.src.entity else { return self.fail("permissions.requires.entity", vec![]) };
        let name = match self.g.players.get(&from) {
            Some(p) => p.username.clone(),
            None => self.g.entity_view(from).map(|v| v.uuid.to_string()).unwrap_or_default(),
        };
        let Some(team) = self.g.state.team_of(&name).cloned() else { return self.fail("commands.teammsg.failed.noteam", vec![]) };
        let (msg, me) = (Text::lit(a.join(" ")), self.me());
        let members: Vec<i32> = self.g.players.values().filter(|p| team.members.contains(&p.username)).map(|p| p.entity_id).collect();
        self.g.outcome = (true, members.len() as i32);
        for e in members {
            let kind = if e == from { 6 } else { 5 };
            let to = team.shown().hover_text(&Text::tr("chat.type.team.hover", vec![])).suggest("/teammsg ");
            self.send(e, &encode_disguised_chat_to(&msg, kind, &me, Some(&to), self.comp()));
        }
        Some(())
    }

    fn emote(&mut self, a: &[&str]) -> Done {
        if a.is_empty() {
            return None;
        }
        let p = encode_disguised_chat(&Text::lit(a.join(" ")), 1, &self.me(), self.comp());
        self.all(p);
        self.g.outcome = (true, 1);
        Some(())
    }

    /// Component argument made of the remaining input, which is kept as it is now.
    fn text_arg(&mut self, a: &[&str]) -> Option<(Text, Comp)> {
        let t = Self::text_tag(a)?;
        if !resolve::depends(&t) {
            return Some((component(&t), Comp(a.join(" "))));
        }
        let t = self.rt.text_now(self.g, &self.src, t).map_err(|why| self.why = Some(why)).ok()?;
        Some((component(&t), Comp(to_snbt(&t))))
    }

    fn text_tag(a: &[&str]) -> Option<Tag> {
        parse_snbt(&a.join(" ")).ok().filter(|t| matches!(t, Tag::String(_) | Tag::Compound(_) | Tag::List(_)))
    }

    /// Show a text to players, to each as it is for them. `false` if something in it has no meaning, which was reported.
    fn send_text(&mut self, l: &[EntityView], t: &Tag, packet: impl Fn(&Text) -> bytes::Bytes) -> bool {
        if !resolve::depends(t) {
            let p = packet(&component(t));
            l.iter().for_each(|e| self.send(e.eid, &p));
            return true;
        }
        for e in l {
            let to = resolve::For { g: self.g, src: &self.src, reader: Some(e.eid) };
            match self.rt.resolve_text(&to, t) {
                Ok(t) => self.send(e.eid, &packet(&component(&t))),
                Err(why) => {
                    self.rt.cmd_failure(self.g, self.eid, why);
                    return false;
                }
            }
        }
        true
    }

    fn tellraw(&mut self, a: &[&str]) -> Done {
        let [who, text @ ..] = a else { return None };
        let t = Self::text_tag(text)?;
        let Ok(l) = self.players(who) else { return Some(()) };
        let comp = self.comp();
        if self.send_text(&l, &t, |t| encode_system_chat_text(t, false, comp)) {
            self.g.outcome = (true, l.len() as i32);
        }
        Some(())
    }

    fn title(&mut self, a: &[&str]) -> Done {
        let [who, what, rest @ ..] = a else { return None };
        let comp = self.comp();
        let (packet, key) = match (*what, rest) {
            ("clear" | "reset", []) => {
                let reset = *what == "reset";
                (build_packet(play_cb::CLEAR_TITLES, comp, |w| w.write_bool(reset)), if reset { "reset" } else { "cleared" }.to_string())
            }
            ("title" | "subtitle" | "actionbar", text) if !text.is_empty() => {
                let t = Self::text_tag(text)?;
                let kind = match *what {
                    "title" => play_cb::SET_TITLE_TEXT,
                    "subtitle" => play_cb::SET_SUBTITLE_TEXT,
                    _ => play_cb::SET_ACTION_BAR_TEXT,
                };
                let Ok(l) = self.players(who) else { return Some(()) };
                if !self.send_text(&l, &t, |t| build_packet(kind, comp, |w| t.write_nbt(w))) {
                    return Some(());
                }
                return self.counted(&format!("commands.title.show.{what}"), vec![], &l, true);
            }
            ("times", [i, s, o]) => {
                let t = |s: &str| super::tick_rate::parse_time_argument(s, 0);
                let (i, s, o) = (t(i)?, t(s)?, t(o)?);
                let p = build_packet(play_cb::SET_TITLES_ANIMATION, comp, |w| [i, s, o].iter().for_each(|v| w.write_i32(*v)));
                (p, "times".to_string())
            }
            _ => return None,
        };
        let Ok(l) = self.players(who) else { return Some(()) };
        l.iter().for_each(|e| self.send(e.eid, &packet));
        self.counted(&format!("commands.title.{key}"), vec![], &l, true)
    }

    fn playsound(&mut self, a: &[&str]) -> Done {
        let [sound, rest @ ..] = a else { return None };
        let source = rest.first().map_or(Some(0), |s| SOUND_SOURCES.iter().position(|x| x == s))?;
        let who = rest.get(1).copied().unwrap_or("@s");
        let at = if rest.len() > 2 { parse_vec3(rest.get(2..5)?, &self.src, true)? } else { self.src.pos };
        let num = |i: usize, d: f32| rest.get(i).map_or(Some(d), |s| s.parse::<f32>().ok());
        let (volume, pitch, min) = (num(5, 1.0)?, num(6, 1.0)?, num(7, 0.0)?);
        if volume < 0.0 || !(0.0..=2.0).contains(&pitch) || !(0.0..=1.0).contains(&min) || rest.len() > 8 {
            return None;
        }
        let Ok(l) = self.players(who) else { return Some(()) };
        let range = if volume > 1.0 { 16.0 * volume as f64 } else { 16.0 };
        let seed = self.g.worlds.first.rand_u64() as i64;
        let name = sound.strip_prefix("minecraft:").unwrap_or(sound);
        let known = atomic_data::sound_event_id(name);
        let mut heard = Vec::new();
        for t in l.into_iter().filter(|t| t.dim == self.src.dim) {
            let d = [at.0 - t.pos.0, at.1 - t.pos.1, at.2 - t.pos.2];
            let d2 = d.iter().map(|v| v * v).sum::<f64>();
            let (mut p, mut v) = (at, volume);
            if d2 > range * range {
                if min <= 0.0 {
                    continue;
                }
                let s = d2.sqrt();
                p = (t.pos.0 + d[0] / s * 2.0, t.pos.1 + d[1] / s * 2.0, t.pos.2 + d[2] / s * 2.0);
                v = min;
            }
            let packet = match known {
                Some(i) => encode_sound(i, source as i32, p, v, pitch, seed, self.comp()),
                None => build_packet(play_cb::SOUND, self.comp(), |w| {
                    // A sound outside the registry travels by name.
                    w.write_varint(0);
                    w.write_str(&id(sound));
                    w.write_bool(false);
                    w.write_varint(source as i32);
                    [p.0, p.1, p.2].iter().for_each(|c| w.write_i32((c * 8.0) as i32));
                    w.write_f32(v);
                    w.write_f32(pitch);
                    w.write_i64(seed);
                }),
            };
            self.send(t.eid, &packet);
            heard.push(t);
        }
        if heard.is_empty() {
            return self.fail("commands.playsound.failed", vec![]);
        }
        self.counted("commands.playsound.success", vec![n(id(sound))], &heard, true)
    }

    fn stopsound(&mut self, a: &[&str]) -> Done {
        let [who, rest @ ..] = a else { return None };
        let source = match rest.first() {
            None | Some(&"*") => None,
            Some(s) => Some(SOUND_SOURCES.iter().position(|x| x == s)?),
        };
        let sound = rest.get(1).map(|s| id(s));
        if rest.len() > 2 {
            return None;
        }
        let Ok(l) = self.players(who) else { return Some(()) };
        let p = build_packet(play_cb::STOP_SOUND, self.comp(), |w| {
            w.write_u8(source.is_some() as u8 | (sound.is_some() as u8) << 1);
            if let Some(s) = source {
                w.write_varint(s as i32);
            }
            if let Some(s) = &sound {
                w.write_str(s);
            }
        });
        l.iter().for_each(|e| self.send(e.eid, &p));
        let mut args = Vec::new();
        args.extend(sound.as_ref().map(n));
        args.extend(source.map(|s| Text::lit(SOUND_SOURCES[s])));
        let what = if sound.is_some() { "sound" } else { "any" };
        let from = if source.is_some() { "source" } else { "sourceless" };
        self.ok(&format!("commands.stopsound.success.{from}.{what}"), args, true)
    }

    fn particle(&mut self, a: &[&str]) -> Done {
        let [what, rest @ ..] = a else { return None };
        let (name, options) = match what.find('{') {
            Some(i) => (&what[..i], super::nbt::parse_snbt_compound(&what[i..]).ok()),
            None => (*what, None),
        };
        let name = name.strip_prefix("minecraft:").unwrap_or(name);
        let Some(kind) = particle_id(name) else {
            let msg = Text::tr("particle.notFound", vec![n(id(name))]);
            self.rt.cmd_failure(self.g, self.eid, syntax_error(msg, self.line, self.line.len()));
            return Some(());
        };
        let at = if rest.is_empty() { self.src.pos } else { parse_vec3(rest.get(..3)?, &self.src, true)? };
        let f = |i: usize, d: f64| rest.get(i).map_or(Some(d), |s| s.trim_start_matches('~').parse::<f64>().ok());
        let delta = [f(3, 0.0)?, f(4, 0.0)?, f(5, 0.0)?];
        let (speed, count) = (f(6, 0.0)? as f32, f(7, 0.0)? as i32);
        let force = match rest.get(8) {
            Some(&"force") => true,
            None | Some(&"normal") => false,
            _ => return None,
        };
        let body = particle_options(name, options.as_ref())?;
        let l = match rest.get(9) {
            Some(who) => match self.players(who) {
                Ok(l) => l,
                Err(()) => return Some(()),
            },
            None => self.g.entity_views().into_iter().filter(|e| e.kind == EntityKind::Player).collect(),
        };
        let p = build_packet(play_cb::LEVEL_PARTICLES, self.comp(), |w| {
            w.write_bool(force);
            w.write_bool(false);
            [at.0, at.1, at.2].iter().for_each(|v| w.write_f64(*v));
            delta.iter().for_each(|v| w.write_f32(*v as f32));
            w.write_f32(speed);
            w.write_i32(count);
            w.write_varint(kind);
            w.write_bytes(&body);
        });
        let range = if force { 512.0 } else { 32.0 };
        let mut seen = 0;
        for t in l.iter().filter(|t| t.dim == self.src.dim) {
            // Player.blockPosition().closerToCenterThan
            let c = [t.pos.0.floor() + 0.5, t.pos.1.floor() + 0.5, t.pos.2.floor() + 0.5];
            if (c[0] - at.0).powi(2) + (c[1] - at.1).powi(2) + (c[2] - at.2).powi(2) < range * range {
                self.send(t.eid, &p);
                seen += 1;
            }
        }
        if seen == 0 {
            return self.fail("commands.particle.failed", vec![]);
        }
        self.ok("commands.particle.success", vec![n(id(name))], true)
    }

    fn border(&mut self, a: &[&str]) -> Done {
        let mut b = self.g.border(self.src.dim).unwrap_or_default();
        let old = b;
        let f2 = |v: f64| Text::lit(format!("{v:.2}"));
        let comp = self.comp();
        let nonneg = |s: &str| s.parse::<f32>().ok().filter(|v| *v >= 0.0);
        let (key, args, packet): (&str, Vec<Text>, Option<bytes::Bytes>) = match a {
            ["get"] => {
                let size = Text::lit(format!("{:.0}", b.size()));
                return self.ok("commands.worldborder.get", vec![size], false);
            }
            [op @ ("add" | "set"), v, rest @ ..] if rest.len() < 2 => {
                let v: f64 = v.parse().ok()?;
                let time: i64 = rest.first().map_or(Some(0), |s| s.parse().ok())?;
                let size = b.size();
                let to = if *op == "add" { size + v } else { v };
                let timed = !rest.is_empty();
                let time = if *op == "add" && timed { time * 1000 + b.left_ms() } else { time * 1000 };
                if to == size {
                    return self.fail("commands.worldborder.set.failed.nochange", vec![]);
                } else if to < 1.0 {
                    return self.fail("commands.worldborder.set.failed.small", vec![]);
                } else if to > MAX_BORDER {
                    return self.fail("commands.worldborder.set.failed.big", vec![Text::lit("5.999997E7")]);
                }
                let now = now_ms();
                (b.from, b.to, b.start, b.end) = (size, to, now, now + time.max(0) as u64);
                let shown = Text::lit(format!("{to:.1}"));
                if time > 0 {
                    let p = build_packet(play_cb::SET_BORDER_LERP_SIZE, comp, |w| {
                        w.write_f64(size);
                        w.write_f64(to);
                        w.write_varlong(time);
                    });
                    let key = if to > size { "commands.worldborder.set.grow" } else { "commands.worldborder.set.shrink" };
                    (key, vec![shown, n(time / 1000)], Some(p))
                } else {
                    let p = build_packet(play_cb::SET_BORDER_SIZE, comp, |w| w.write_f64(to));
                    ("commands.worldborder.set.immediate", vec![shown], Some(p))
                }
            }
            ["center", x, z] => {
                let (x, _, z) = parse_vec3(&[x, "0", z], &self.src, true)?;
                let (x, z) = (x as f32 as f64, z as f32 as f64);
                if (b.x, b.z) == (x, z) {
                    return self.fail("commands.worldborder.center.failed", vec![]);
                } else if x.abs() > 2.999_998_4e7 || z.abs() > 2.999_998_4e7 {
                    return self.fail("commands.worldborder.set.failed.far", vec![Text::lit("2.9999984E7")]);
                }
                (b.x, b.z) = (x, z);
                let p = build_packet(play_cb::SET_BORDER_CENTER, comp, |w| {
                    w.write_f64(x);
                    w.write_f64(z);
                });
                ("commands.worldborder.center.success", vec![f2(x), f2(z)], Some(p))
            }
            ["damage", "amount", v] => {
                b.damage = nonneg(v)? as f64;
                if b.damage == old.damage {
                    return self.fail("commands.worldborder.damage.amount.failed", vec![]);
                }
                ("commands.worldborder.damage.amount.success", vec![f2(b.damage)], None)
            }
            ["damage", "buffer", v] => {
                b.buffer = nonneg(v)? as f64;
                if b.buffer == old.buffer {
                    return self.fail("commands.worldborder.damage.buffer.failed", vec![]);
                }
                ("commands.worldborder.damage.buffer.success", vec![f2(b.buffer)], None)
            }
            ["warning", what @ ("distance" | "time"), v] => {
                let v: i32 = v.parse().ok().filter(|v| *v >= 0)?;
                let time = *what == "time";
                let field = if time { &mut b.warning_time } else { &mut b.warning_blocks };
                if *field == v {
                    return self.fail(&format!("commands.worldborder.warning.{what}.failed"), vec![]);
                }
                *field = v;
                let kind = if time { play_cb::SET_BORDER_WARNING_DELAY } else { play_cb::SET_BORDER_WARNING_DISTANCE };
                let p = build_packet(kind, comp, |w| w.write_varint(v));
                let key = if time { "commands.worldborder.warning.time.success" } else { "commands.worldborder.warning.distance.success" };
                (key, vec![n(v)], Some(p))
            }
            _ => return None,
        };
        self.g.set_border(self.src.dim, b);
        self.g.survival_dirty = true;
        for pl in packet.iter().flat_map(|_| self.g.players.values()).filter(|p| p.dimension.world == self.src.dim.world) {
            let _ = packet.iter().try_for_each(|p| pl.tx.try_send(p.clone()));
        }
        self.ok(key, args, true)
    }

    fn bossbar(&mut self, a: &[&str]) -> Done {
        let comp = self.comp();
        match a {
            ["list"] => {
                let b = &self.g.state.bars;
                let ids: Vec<&str> = b.iter().map(|b| b.id.as_str()).collect();
                let l: Vec<Text> = location_order(&ids).into_iter().map(|i| b[i].shown()).collect();
                self.g.result = Some(l.len() as i32);
                if l.is_empty() {
                    return self.ok("commands.bossbar.list.bars.none", vec![], false);
                }
                return self.ok("commands.bossbar.list.bars.some", vec![n(l.len()), format_list(l)], false);
            }
            ["add", name, text @ ..] => {
                let (_, c) = self.text_arg(text)?;
                let name = id(name);
                if self.g.state.bars.iter().any(|b| b.id == name) {
                    return self.fail("commands.bossbar.create.failed", vec![n(name)]);
                }
                let bar = BossBar {
                    id: name,
                    uuid: Uuid::new_v4(),
                    name: c,
                    color: 6,
                    style: 0,
                    value: 0,
                    max: 100,
                    visible: true,
                    players: Vec::new(),
                };
                let shown = bar.shown();
                self.g.state.bars.push(bar);
                self.g.result = Some(self.g.state.bars.len() as i32);
                self.g.survival_dirty = true;
                return self.ok("commands.bossbar.create.success", vec![shown], true);
            }
            _ => {}
        }
        let [op @ ("remove" | "get" | "set"), name, rest @ ..] = a else { return None };
        let Some(i) = self.g.state.bars.iter().position(|b| b.id == id(name)) else {
            return self.fail("commands.bossbar.unknown", vec![n(id(name))]);
        };
        let watching = |c: &Cmd, b: &BossBar| -> Vec<(i32, String)> {
            c.g.players.values().filter(|p| b.players.contains(&p.uuid)).map(|p| (p.entity_id, p.username.clone())).collect()
        };
        let bar = self.g.state.bars[i].clone();
        let shown = bar.shown();
        let seen = watching(self, &bar);
        self.g.survival_dirty = true;
        match (*op, rest) {
            ("remove", []) => {
                self.g.state.bars.remove(i);
                self.g.result = Some(self.g.state.bars.len() as i32);
                let p = bar.packet(1, comp);
                seen.iter().for_each(|s| self.send(s.0, &p));
                self.ok("commands.bossbar.remove.success", vec![shown], true)
            }
            ("get", [what @ ("value" | "max")]) => {
                let v = if *what == "max" { bar.max } else { bar.value };
                self.g.result = Some(v);
                self.ok(&format!("commands.bossbar.get.{what}"), vec![shown, n(v)], true)
            }
            ("get", ["visible"]) => {
                let key = if bar.visible { "visible" } else { "hidden" };
                self.g.result = Some(bar.visible as i32);
                self.ok(&format!("commands.bossbar.get.visible.{key}"), vec![shown], true)
            }
            ("get", ["players"]) => {
                self.g.result = Some(seen.len() as i32);
                if seen.is_empty() {
                    return self.ok("commands.bossbar.get.players.none", vec![shown], true);
                }
                let names = format_list(seen.iter().map(|s| self.g.entity_view(s.0).map_or(Text::lit(&*s.1), |v| v.display_name())).collect());
                self.ok("commands.bossbar.get.players.some", vec![shown, n(seen.len()), names], true)
            }
            ("set", [what, v @ ..]) => {
                let mut b = bar.clone();
                let packet = match (*what, v) {
                    ("name", text) if !text.is_empty() => {
                        b.name = self.text_arg(text)?.1;
                        if b.name == bar.name {
                            return self.fail("commands.bossbar.set.name.unchanged", vec![]);
                        }
                        3
                    }
                    ("color", [c]) => {
                        b.color = BAR_COLORS.iter().position(|x| x == c)? as u8;
                        if b.color == bar.color {
                            return self.fail("commands.bossbar.set.color.unchanged", vec![]);
                        }
                        4
                    }
                    ("style", [s]) => {
                        b.style = BAR_STYLES.iter().position(|x| x == s)? as u8;
                        if b.style == bar.style {
                            return self.fail("commands.bossbar.set.style.unchanged", vec![]);
                        }
                        4
                    }
                    ("value", [v]) => {
                        b.value = v.parse().ok().filter(|v| *v >= 0)?;
                        if b.value == bar.value {
                            return self.fail("commands.bossbar.set.value.unchanged", vec![]);
                        }
                        2
                    }
                    ("max", [v]) => {
                        b.max = v.parse().ok().filter(|v| *v >= 1)?;
                        if b.max == bar.max {
                            return self.fail("commands.bossbar.set.max.unchanged", vec![]);
                        }
                        2
                    }
                    ("visible", [v]) => {
                        b.visible = v.parse().ok()?;
                        let key = if b.visible { "visible" } else { "hidden" };
                        if b.visible == bar.visible {
                            return self.fail(&format!("commands.bossbar.set.visibility.unchanged.{key}"), vec![]);
                        }
                        let p = b.packet(if b.visible { 0 } else { 1 }, comp);
                        seen.iter().for_each(|s| self.send(s.0, &p));
                        self.g.state.bars[i] = b;
                        return self.ok(&format!("commands.bossbar.set.visible.success.{key}"), vec![shown], true);
                    }
                    ("players", who) if who.len() < 2 => {
                        let l = match who.first() {
                            Some(t) => match self.players(t) {
                                Ok(l) => l,
                                Err(()) => return Some(()),
                            },
                            None => Vec::new(),
                        };
                        b.players = l.iter().map(|e| e.uuid).collect();
                        let same = b.players.len() == bar.players.len() && b.players.iter().all(|p| bar.players.contains(p));
                        if same {
                            return self.fail("commands.bossbar.set.players.unchanged", vec![]);
                        }
                        let now = watching(self, &b);
                        if b.visible {
                            let (add, remove) = (b.packet(0, comp), b.packet(1, comp));
                            now.iter().filter(|p| !seen.contains(p)).for_each(|p| self.send(p.0, &add));
                            seen.iter().filter(|p| !now.contains(p)).for_each(|p| self.send(p.0, &remove));
                        }
                        self.g.state.bars[i] = b;
                        if l.is_empty() {
                            return self.ok("commands.bossbar.set.players.success.none", vec![shown], true);
                        }
                        let names = format_list(l.iter().map(|e| e.display_name()).collect());
                        return self.ok("commands.bossbar.set.players.success.some", vec![shown, n(l.len()), names], true);
                    }
                    _ => return None,
                };
                let shown = b.shown();
                if b.visible {
                    let p = b.packet(packet, comp);
                    seen.iter().for_each(|s| self.send(s.0, &p));
                }
                let mut args = vec![shown];
                match *what {
                    "value" => args.push(n(b.value)),
                    "max" => args.push(n(b.max)),
                    _ => {}
                }
                self.g.state.bars[i] = b;
                self.ok(&format!("commands.bossbar.set.{what}.success"), args, true)
            }
            _ => None,
        }
    }

    fn members(&mut self, tok: &str) -> Option<Vec<(String, Text)>> {
        if tok.starts_with('@') {
            // Failures are reported there.
            self.targets(tok, Want::Entities)?;
        }
        match self.rt.score_holders(self.g, &self.src, tok) {
            Ok(l) => Some(l),
            Err(e) => {
                self.rt.cmd_failure(self.g, self.eid, e);
                None
            }
        }
    }

    fn leave(&mut self, who: &str) {
        let comp = self.comp();
        let mut out = Vec::new();
        for t in &mut self.g.state.teams {
            if t.members.iter().any(|m| m == who) {
                t.members.retain(|m| m != who);
                out.push(t.packet(4, &[who.to_string()], comp));
            }
        }
        out.into_iter().for_each(|p| self.all(p));
    }

    fn team(&mut self, a: &[&str]) -> Done {
        let comp = self.comp();
        let unknown = |c: &mut Cmd, name: &str| c.fail("team.notFound", vec![Text::lit(name)]);
        self.g.survival_dirty = true;
        match a {
            ["list"] => {
                let t = &self.g.state.teams;
                let names: Vec<&str> = t.iter().map(|t| t.name.as_str()).collect();
                let l: Vec<Text> = fastutil_order(&names).into_iter().map(|i| t[i].shown()).collect();
                if l.is_empty() {
                    return self.ok("commands.team.list.teams.empty", vec![], false);
                }
                self.ok("commands.team.list.teams.success", vec![n(l.len()), format_list(l)], false)
            }
            ["add", name, text @ ..] => {
                let shown = if text.is_empty() { None } else { Some(self.text_arg(text)?.1) };
                if self.g.state.teams.iter().any(|t| t.name == *name) {
                    return self.fail("commands.team.add.duplicate", vec![]);
                }
                let mut t = Team::new(name);
                t.display = shown.unwrap_or(t.display);
                self.all(t.packet(0, &[], comp));
                let shown = t.shown();
                self.g.state.teams.push(t);
                self.ok("commands.team.add.success", vec![shown], true)
            }
            ["leave", who] => {
                let Some(l) = self.members(who) else { return Some(()) };
                l.iter().for_each(|m| self.leave(&m.0));
                let l = self.members(who).unwrap_or(l);
                match &l[..] {
                    [one] => self.ok("commands.team.leave.success.single", vec![one.1.clone()], true),
                    _ => self.ok("commands.team.leave.success.multiple", vec![n(l.len())], true),
                }
            }
            [op @ ("list" | "remove" | "empty" | "join" | "modify"), name, rest @ ..] => {
                let Some(i) = self.g.state.teams.iter().position(|t| t.name == *name) else { return unknown(self, name) };
                let team = self.g.state.teams[i].clone();
                let shown = team.shown();
                match (*op, rest) {
                    ("list", []) => {
                        if team.members.is_empty() {
                            return self.ok("commands.team.list.members.empty", vec![shown], false);
                        }
                        let count = n(team.members.len());
                        self.ok("commands.team.list.members.success", vec![shown, count, sorted(team.members)], false)
                    }
                    ("remove", []) => {
                        self.g.state.teams.remove(i);
                        self.all(team.packet(1, &[], comp));
                        self.ok("commands.team.remove.success", vec![shown], true)
                    }
                    ("empty", []) => {
                        if team.members.is_empty() {
                            return self.fail("commands.team.empty.unchanged", vec![]);
                        }
                        self.g.state.teams[i].members.clear();
                        self.all(team.packet(4, &team.members, comp));
                        self.ok("commands.team.empty.success", vec![n(team.members.len()), shown], true)
                    }
                    ("join", who) if who.len() < 2 => {
                        let Some(l) = self.members(who.first().copied().unwrap_or("@s")) else { return Some(()) };
                        for m in &l {
                            self.leave(&m.0);
                            self.g.state.teams[i].members.push(m.0.clone());
                            self.all(team.packet(3, &[m.0.clone()], comp));
                        }
                        match &l[..] {
                            // The name shown already carries the decoration of the team.
                            [one] => {
                                let views = self.g.entity_views();
                                let name = views.iter().find(|e| e.name.as_deref() == Some(&one.0) || e.uuid.to_string() == one.0);
                                let name = name.map_or(one.1.clone(), |e| e.holder_display());
                                self.ok("commands.team.join.success.single", vec![name, shown], true)
                            }
                            _ => self.ok("commands.team.join.success.multiple", vec![n(l.len()), shown], true),
                        }
                    }
                    ("modify", [option, v @ ..]) if !v.is_empty() => {
                        let mut t = team.clone();
                        let (key, args): (String, Vec<Text>) = match *option {
                            "displayName" => {
                                t.display = self.text_arg(v)?.1;
                                if t.display == team.display {
                                    return self.fail("commands.team.option.name.unchanged", vec![]);
                                }
                                ("name.success".into(), vec![t.shown()])
                            }
                            "color" => {
                                let Some(c) = FORMATS.iter().position(|f| f == &v[0]) else {
                                    let msg = Text::tr("argument.color.invalid", vec![Text::lit(v[0])]);
                                    self.rt.cmd_failure(self.g, self.eid, syntax_error(msg, self.line, self.line.len()));
                                    return Some(());
                                };
                                t.color = c as u8;
                                if t.color == team.color {
                                    return self.fail("commands.team.option.color.unchanged", vec![]);
                                }
                                ("color.success".into(), vec![t.shown(), Text::lit(v[0])])
                            }
                            "friendlyFire" | "seeFriendlyInvisibles" => {
                                let on: bool = v[0].parse().ok()?;
                                let fire = *option == "friendlyFire";
                                let key = if fire { "friendlyfire" } else { *option };
                                let field = if fire { &mut t.friendly_fire } else { &mut t.see_invisible };
                                if *field == on {
                                    let s = if on { "Enabled" } else { "Disabled" };
                                    return self.fail(&format!("commands.team.option.{key}.already{s}"), vec![]);
                                }
                                *field = on;
                                (format!("{key}.{}", if on { "enabled" } else { "disabled" }), vec![shown])
                            }
                            "nametagVisibility" | "deathMessageVisibility" | "collisionRule" => {
                                let rule = *option == "collisionRule";
                                let names = if rule { &COLLISION } else { &VISIBILITY };
                                let k = names.iter().position(|x| x == &v[0])? as u8;
                                let field = match *option {
                                    "nametagVisibility" => &mut t.nametag,
                                    "deathMessageVisibility" => &mut t.death,
                                    _ => &mut t.collision,
                                };
                                if *field == k {
                                    return self.fail(&format!("commands.team.option.{option}.unchanged"), vec![]);
                                }
                                *field = k;
                                let kind = if rule { "team.collision" } else { "team.visibility" };
                                (format!("{option}.success"), vec![shown, Text::tr(format!("{kind}.{}", v[0]), vec![])])
                            }
                            "prefix" | "suffix" => {
                                let (text, c) = self.text_arg(v)?;
                                *if *option == "prefix" { &mut t.prefix } else { &mut t.suffix } = c;
                                self.all(t.packet(2, &[], comp));
                                self.g.state.teams[i] = t;
                                return self.ok(&format!("commands.team.option.{option}.success"), vec![text], false);
                            }
                            _ => return None,
                        };
                        self.all(t.packet(2, &[], comp));
                        self.g.state.teams[i] = t;
                        self.ok(&format!("commands.team.option.{key}"), args, true)
                    }
                    _ => None,
                }
            }
            _ => None,
        }
    }

    fn forceload(&mut self, a: &[&str]) -> Done {
        let dim = self.src.dim;
        let dname = || Text::lit(dim.registry_name());
        let column = |x: &str, z: &str, s: &Source| parse_block_pos(&[x, "~", z], s).map(|p| (p.0, p.2));
        let shown = |c: ChunkPos| Text::lit(format!("[{}, {}]", c.x, c.z));
        let here: Vec<ChunkPos> = self.g.state.forced.iter().filter(|f| f.0 == dim).map(|f| ChunkPos::new(f.1, f.2)).collect();
        match a {
            ["query"] => {
                if here.is_empty() {
                    return self.fail("commands.forceload.added.none", vec![dname()]);
                }
                let mut l = here;
                l.sort_by_key(|c| (c.z as i64) << 32 | c.x as u32 as i64);
                let names = l.iter().map(|c| format!("[{}, {}]", c.x, c.z)).collect::<Vec<_>>().join(", ");
                if l.len() == 1 {
                    return self.ok("commands.forceload.list.single", vec![dname(), Text::lit(names)], false);
                }
                self.ok("commands.forceload.list.multiple", vec![n(l.len()), dname(), Text::lit(names)], false)
            }
            ["query", x, z] => {
                let (x, z) = column(x, z, &self.src)?;
                let c = ChunkPos::from_block(x, z);
                if here.contains(&c) {
                    return self.ok("commands.forceload.query.success", vec![shown(c), dname()], false);
                }
                self.fail("commands.forceload.query.failure", vec![shown(c), dname()])
            }
            ["remove", "all"] => {
                self.g.state.forced.retain(|f| f.0 != dim);
                self.ok("commands.forceload.removed.all", vec![dname()], true)
            }
            [op @ ("add" | "remove"), at @ ..] if at.len() == 2 || at.len() == 4 => {
                let p = column(at[0], at[1], &self.src)?;
                let q = if at.len() == 4 { column(at[2], at[3], &self.src)? } else { p };
                let lo = ChunkPos::from_block(p.0.min(q.0), p.1.min(q.1));
                let hi = ChunkPos::from_block(p.0.max(q.0), p.1.max(q.1));
                let total = (hi.x - lo.x + 1) as i64 * (hi.z - lo.z + 1) as i64;
                if total > 256 {
                    return self.fail("commands.forceload.toobig", vec![n(256), n(total)]);
                }
                let add = *op == "add";
                let mut changed = Vec::new();
                for x in lo.x..=hi.x {
                    for z in lo.z..=hi.z {
                        let c = ChunkPos::new(x, z);
                        if here.contains(&c) != add {
                            changed.push(c);
                        }
                    }
                }
                let key = if add { "added" } else { "removed" };
                if changed.is_empty() {
                    return self.fail(&format!("commands.forceload.{key}.failure"), vec![]);
                }
                for c in &changed {
                    if add {
                        self.g.state.forced.push((dim, c.x, c.z));
                    } else {
                        self.g.state.forced.retain(|f| *f != (dim, c.x, c.z));
                    }
                }
                self.g.survival_dirty = true;
                if let [one] = changed[..] {
                    return self.ok(&format!("commands.forceload.{key}.single"), vec![shown(one), dname()], true);
                }
                self.ok(&format!("commands.forceload.{key}.multiple"), vec![n(changed.len()), dname(), shown(lo), shown(hi)], true)
            }
            _ => None,
        }
    }

    fn spreadplayers(&mut self, a: &[&str]) -> Done {
        let (x, z, spread, range, rest) = match a {
            [x, z, s, r, rest @ ..] => (*x, *z, s.parse::<f32>().ok()?, r.parse::<f32>().ok()?, rest),
            _ => return None,
        };
        let dim = self.src.dim;
        let (max, teams, who) = match rest {
            ["under", h, t, who] => (h.parse::<i32>().ok()?, t.parse::<bool>().ok()?, *who),
            [t, who] => (dim.max_y() + 1, t.parse::<bool>().ok()?, *who),
            _ => return None,
        };
        if spread < 0.0 || range < 1.0 {
            return None;
        }
        let (cx, _, cz) = parse_vec3(&[x, "0", z], &self.src, true)?;
        let (cx, cz) = (cx as f32, cz as f32);
        let Some(l) = self.targets(who, Want::Entities) else { return Some(()) };
        if max < dim.min_y() {
            return self.fail("commands.spreadplayers.failed.invalid.height", vec![n(max), n(dim.min_y())]);
        }
        // Entities of a team move together.
        let team = |g: &TenantInner, e: &EntityView| {
            e.name.as_ref().filter(|_| e.kind == EntityKind::Player).and_then(|p| g.state.team_of(p)).map(|t| t.name.clone())
        };
        let mut groups: Vec<Option<String>> = Vec::new();
        if teams {
            for e in &l {
                let t = team(self.g, e);
                if !groups.contains(&t) {
                    groups.push(t);
                }
            }
        }
        let count = if teams { groups.len() } else { l.len() };
        let (lo, hi) = ([cx as f64 - range as f64, cz as f64 - range as f64], [cx as f64 + range as f64, cz as f64 + range as f64]);
        self.g.world_for_mut(dim);
        let mut r = crate::mob::Rng(self.g.worlds.first.rand_u64());
        let mut place = || [lo[0] + r.f64() * (hi[0] - lo[0]), lo[1] + r.f64() * (hi[1] - lo[1])];
        let mut at: Vec<[f64; 2]> = (0..count).map(|_| place()).collect();
        let dist = |a: &[f64; 2], b: &[f64; 2]| ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt();
        let w = self.g.world_for(dim)?;
        let ground = |p: &[f64; 2]| -> i32 {
            let (x, z) = (p[0].floor() as i32, p[1].floor() as i32);
            let air = |y: i32| blocks::is_air(w.get_block(BlockPos::new(x, y, z)));
            let (mut a, mut b, mut y) = (air(max + 1), air(max), max);
            while y > dim.min_y() {
                y -= 1;
                let c = air(y);
                if !c && b && a {
                    return y + 1;
                }
                (a, b) = (b, c);
            }
            max + 1
        };
        let mut nearest = 0.0f64;
        let mut again = true;
        let mut rounds = 0;
        while rounds < 10_000 && again {
            again = false;
            nearest = f32::MAX as f64;
            for i in 0..count {
                let mut away = [0.0; 2];
                let mut close = 0;
                for j in (0..count).filter(|j| *j != i) {
                    let d = dist(&at[i], &at[j]);
                    nearest = nearest.min(d);
                    if d < spread as f64 {
                        close += 1;
                        away[0] += at[j][0] - at[i][0];
                        away[1] += at[j][1] - at[i][1];
                    }
                }
                if close > 0 {
                    let v = away.map(|v| v / close as f64);
                    let len = (v[0] * v[0] + v[1] * v[1]).sqrt();
                    at[i] = if len > 0.0 { [at[i][0] - v[0] / len, at[i][1] - v[1] / len] } else { place() };
                    again = true;
                }
                for k in 0..2 {
                    let c = at[i][k].clamp(lo[k], hi[k]);
                    again |= c != at[i][k];
                    at[i][k] = c;
                }
            }
            if !again {
                for p in at.iter_mut() {
                    let y = ground(p) - 1;
                    let st = w.get_block(BlockPos::new(p[0].floor() as i32, y, p[1].floor() as i32));
                    let bad = atomic_data::state_bits::fluid_kind(st) != 0 || atomic_world::vredstone::tagged(st, "fire");
                    if y >= max || bad {
                        *p = place();
                        again = true;
                    }
                }
            }
            rounds += 1;
        }
        let what = if teams { "teams" } else { "entities" };
        let centre = [n(cx), n(cz)];
        if rounds >= 10_000 {
            let d = if nearest == f32::MAX as f64 { 0.0 } else { nearest };
            let args = vec![n(count), centre[0].clone(), centre[1].clone(), Text::lit(format!("{d:.2}"))];
            return self.fail(&format!("commands.spreadplayers.failed.{what}"), args);
        }
        let spots: Vec<(f64, f64, f64)> = at.iter().map(|p| (p[0].floor() + 0.5, ground(p) as f64, p[1].floor() + 0.5)).collect();
        let mut sum = 0.0;
        for (i, e) in l.iter().enumerate() {
            let k = if teams { groups.iter().position(|t| *t == team(self.g, e)).unwrap_or(0) } else { i };
            self.rt.command_teleports(self.g, e, dim, spots[k], None, 0);
            let d = (0..count).filter(|j| *j != k).map(|j| dist(&at[k], &at[j])).fold(f64::MAX, f64::min);
            sum += d;
        }
        let mean = if l.len() < 2 { 0.0 } else { sum / l.len() as f64 };
        let args = vec![n(count), centre[0].clone(), centre[1].clone(), Text::lit(format!("{mean:.2}"))];
        self.ok(&format!("commands.spreadplayers.success.{what}"), args, true)
    }

    fn rotate(&mut self, a: &[&str]) -> Done {
        let [who, rest @ ..] = a else { return None };
        let rot = |tok: &str, base: f32| match tok.strip_prefix('~') {
            Some("") => Some(base),
            Some(r) => r.parse::<f32>().ok().map(|v| v + base),
            None => tok.parse().ok(),
        };
        let Some(l) = self.targets(who, Want::SingleEntity) else { return Some(()) };
        let e = &l[0];
        match rest {
            ["facing", "entity", t, anchor @ ..] if anchor.len() < 2 => {
                let Some(t) = self.targets(t, Want::SingleEntity) else { return Some(()) };
                let eyes = anchor.first() == Some(&"eyes");
                let up = if eyes { self.g.eye_height(&t[0]) } else { 0.0 };
                self.rt.look_at(self.g, e.eid, self.src.eyes, (t[0].pos.0, t[0].pos.1 + up, t[0].pos.2), Some((t[0].eid, eyes)));
            }
            ["facing", x, y, z] => {
                let to = parse_vec3(&[x, y, z], &self.src, true)?;
                self.rt.look_at(self.g, e.eid, self.src.eyes, to, None);
            }
            [y, p] => {
                let (yaw, pitch) = (rot(y, self.src.rot.0)?, rot(p, self.src.rot.1)?);
                let turned = (crate::mob::wrap_degrees(yaw), crate::mob::wrap_degrees(pitch).clamp(-90.0, 90.0));
                match self.g.players.get(&e.eid) {
                    // ServerPlayer.forceSetRotation: clients turn themselves
                    Some(p) => {
                        let _ = p.tx.try_send(build_packet(play_cb::PLAYER_ROTATION, self.rt.compression(), |w| {
                            w.write_f32(yaw);
                            w.write_f32(pitch);
                        }));
                    }
                    None => self.rt.teleport_entity_locked(self.g, e, e.dim, e.pos, Some(turned), 0),
                }
            }
            _ => return None,
        }
        self.ok("commands.rotate.success", vec![e.display_name()], true)
    }

    fn whitelist(&mut self, what: whitelist::Do, all: bool) -> Done {
        match self.rt.whitelist(self.g, what) {
            Ok(said) => said.iter().for_each(|one| self.rt.cmd_success(self.g, self.eid, one.text(), all)),
            Err(why) => self.rt.cmd_failure(self.g, self.eid, why.text()),
        }
        Some(())
    }

    fn access(&mut self, root: &str, a: &[&str]) -> Done {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let names = |c: &mut Cmd, tok: &str| -> Option<Vec<String>> {
            if !tok.starts_with('@') {
                return Some(vec![tok.to_string()]);
            }
            Some(c.targets(tok, Want::Players)?.into_iter().filter_map(|e| e.name).collect())
        };
        match (root, a) {
            ("whitelist", ["on" | "off"]) => self.whitelist(whitelist::Do::Turn(a[0] == "on"), true),
            ("whitelist", ["reload"]) => self.whitelist(whitelist::Do::Reload, true),
            ("whitelist", ["list"]) => self.whitelist(whitelist::Do::List, false),
            ("whitelist", [op @ ("add" | "remove"), who]) => {
                let Some(l) = names(self, who) else { return Some(()) };
                self.whitelist(if *op == "add" { whitelist::Do::Add(&l) } else { whitelist::Do::Remove(&l) }, true)
            }
            ("op" | "deop", [who]) => {
                let Some(l) = names(self, who) else { return Some(()) };
                if self.g.home.is_some() {
                    self.rt.op_command(self.g, self.eid, &l, root == "op");
                    return Some(());
                }
                let mut any = false;
                for name in l {
                    // Without a list everybody is an operator.
                    let has = self.g.access.ops.iter().any(|w| w.name.eq_ignore_ascii_case(&name))
                        || root == "op" && self.g.everybody_is_op() && self.g.players.values().any(|p| p.username.eq_ignore_ascii_case(&name));
                    if has == (root == "op") {
                        continue;
                    }
                    if self.g.everybody_is_op() && root == "op" {
                        // Whoever gives out the first one keeps what everybody had until now.
                        if let Some(me) = self.g.players.get(&self.eid).map(|p| p.username.clone()) {
                            self.g.access.ops.push(OpEntry { name: me, level: 4, added_at: now });
                        }
                    }
                    if has {
                        self.g.access.ops.retain(|w| !w.name.eq_ignore_ascii_case(&name));
                    } else {
                        self.g.access.ops.push(OpEntry { name: name.clone(), level: 4, added_at: now });
                    }
                    any = true;
                    if let Some(p) = self.g.players.values().find(|p| p.username.eq_ignore_ascii_case(&name)) {
                        for packet in self.rt.permission_packets(self.g, p) {
                            let _ = p.tx.try_send(packet);
                        }
                    }
                    self.ok(&format!("commands.{root}.success"), vec![Text::lit(name)], true);
                }
                self.g.access_dirty |= any;
                if any { Some(()) } else { self.fail(&format!("commands.{root}.failed"), vec![]) }
            }
            ("ban", [who, reason @ ..]) => {
                let Some(l) = names(self, who) else { return Some(()) };
                let mut any = false;
                for name in l {
                    if self.g.access.banned.iter().any(|b| b.name.eq_ignore_ascii_case(&name)) {
                        continue;
                    }
                    let reason = if reason.is_empty() { "Banned by an operator.".to_string() } else { reason.join(" ") };
                    self.g.access.banned.push(BanEntry { name: name.clone(), reason: reason.clone(), created_at: now });
                    any = true;
                    self.ok("commands.ban.success", vec![Text::lit(name.clone()), Text::lit(reason)], true);
                    self.disconnect(&name, &Text::tr("multiplayer.disconnect.banned", vec![]));
                }
                self.g.access_dirty |= any;
                if any { Some(()) } else { self.fail("commands.ban.failed", vec![]) }
            }
            ("pardon", [who]) => {
                let before = self.g.access.banned.len();
                self.g.access.banned.retain(|b| !b.name.eq_ignore_ascii_case(who));
                if before == self.g.access.banned.len() {
                    return self.fail("commands.pardon.failed", vec![]);
                }
                self.g.access_dirty = true;
                self.ok("commands.pardon.success", vec![Text::lit(*who)], true)
            }
            ("banlist", what @ ([] | ["players"] | ["ips"])) => {
                let mut l = if what.first() == Some(&"ips") { Vec::new() } else { self.g.access.banned.clone() };
                if what.first() != Some(&"players") {
                    l.extend(self.g.access.banned_ips.iter().cloned());
                }
                if l.is_empty() {
                    return self.ok("commands.banlist.none", vec![], false);
                }
                self.ok("commands.banlist.list", vec![n(l.len())], false);
                for b in l {
                    self.ok("commands.banlist.entry", vec![Text::lit(b.name), Text::lit("Server"), Text::lit(b.reason)], false);
                }
                Some(())
            }
            ("kick", [who, reason @ ..]) => {
                let Ok(l) = self.players(who) else { return Some(()) };
                let why = if reason.is_empty() { Text::tr("multiplayer.disconnect.kicked", vec![]) } else { Text::lit(reason.join(" ")) };
                for t in &l {
                    self.ok("commands.kick.success", vec![t.display_name(), why.clone()], true);
                    self.disconnect(t.name.as_deref().unwrap_or(""), &why);
                }
                Some(())
            }
            _ => None,
        }
    }

    fn disconnect(&self, name: &str, why: &Text) {
        if let Some(p) = self.g.players.values().find(|p| p.username.eq_ignore_ascii_case(name)) {
            let _ = p.tx.try_send(build_packet(play_cb::DISCONNECT, self.comp(), |w| why.write_nbt(w)));
            p.tx.close();
        }
    }

    fn trigger(&mut self, a: &[&str]) -> Done {
        let [name, rest @ ..] = a else { return None };
        let v: i32 = match rest {
            [] => 1,
            ["add" | "set", v] => v.parse().ok()?,
            _ => return None,
        };
        let Some(o) = self.g.scoreboard.objective(name).cloned() else {
            return self.fail("arguments.objective.notFound", vec![Text::lit(*name)]);
        };
        if o.criteria != "trigger" {
            return self.fail("commands.trigger.failed.invalid", vec![]);
        }
        let player = self.src.entity.and_then(|e| self.g.players.get(&e)).map(|p| p.username.clone());
        let Some(who) = player else { return self.fail("permissions.requires.player", vec![]) };
        if !self.g.scoreboard.score_mut(&who, name).is_some_and(|s| std::mem::take(&mut s.enabled)) {
            return self.fail("commands.trigger.failed.unprimed", vec![]);
        }
        let add = rest.first() != Some(&"set");
        let now = self.rt.set_score(self.g, &who, name, |old| if add { old.wrapping_add(v) } else { v });
        self.g.result = Some(now);
        match rest {
            [] => self.ok("commands.trigger.simple.success", vec![o.shown()], true),
            ["add", _] => self.ok("commands.trigger.add.success", vec![o.shown(), n(v)], true),
            _ => self.ok("commands.trigger.set.success", vec![o.shown(), n(v)], true),
        }
    }

    fn defaultgamemode(&mut self, a: &[&str]) -> Done {
        let [m] = a else { return None };
        let gm = ["survival", "creative", "adventure", "spectator"].iter().position(|x| x == m)?;
        self.g.meta.gamemode = gm as u8;
        self.g.access_dirty = true;
        self.ok("commands.defaultgamemode.success", vec![Text::tr(format!("gameMode.{m}"), vec![])], true)
    }

    fn ride(&mut self, a: &[&str], interner: &SectionInterner) -> Done {
        let _ = interner;
        match a {
            [who, "dismount"] => {
                let Some(l) = self.targets(who, Want::SingleEntity) else { return Some(()) };
                let Some(v) = self.g.vehicle_of(l[0].eid) else {
                    return self.fail("commands.ride.not_riding", vec![l[0].display_name()]);
                };
                let shown = self.g.entity_view(v).map_or(Text::lit(""), |e| e.display_name());
                self.rt.stop_riding(self.g, l[0].eid);
                self.ok("commands.ride.dismount.success", vec![l[0].display_name(), shown], true)
            }
            [who, "mount", vehicle] => {
                let Some(l) = self.targets(who, Want::SingleEntity) else { return Some(()) };
                let Some(v) = self.targets(vehicle, Want::SingleEntity) else { return Some(()) };
                let names = vec![l[0].display_name(), v[0].display_name()];
                if let Some(cur) = self.g.vehicle_of(l[0].eid) {
                    let on = self.g.entity_view(cur).map_or(Text::lit(""), |e| e.display_name());
                    return self.fail("commands.ride.already_riding", vec![names[0].clone(), on]);
                }
                if v[0].kind == EntityKind::Player {
                    return self.fail("commands.ride.mount.failure.cant_ride_players", vec![]);
                }
                if v[0].dim != l[0].dim {
                    return self.fail("commands.ride.mount.failure.wrong_dimension", vec![]);
                }
                let loops = l[0].eid == v[0].eid || self.g.root_vehicle(v[0].eid) == l[0].eid;
                if loops {
                    return self.fail("commands.ride.mount.failure.loop", vec![]);
                }
                if !self.rt.start_riding(self.g, l[0].eid, v[0].eid, true) {
                    return self.fail("commands.ride.mount.failure.generic", names);
                }
                self.ok("commands.ride.mount.success", names, true)
            }
            _ => None,
        }
    }
}

/// `Entity.lookAt`
pub fn particle_id(name: &str) -> Option<i32> {
    PARTICLES.iter().position(|p| *p == name).map(|i| i as i32)
}

/// Extra data of the particles that have some.
fn particle_options(name: &str, o: Option<&super::nbt::Compound>) -> Option<Vec<u8>> {
    let mut w = PacketWriter::new();
    let color = |k: &str| -> Option<i32> {
        match o?.get(k)? {
            Tag::List(l) => {
                let c = |i: usize| (l.get(i).and_then(Tag::as_f64).unwrap_or(1.0) as f32 * 255.0) as i32 & 255;
                let alpha = if l.len() > 3 { c(3) } else { 255 };
                Some(alpha << 24 | c(0) << 16 | c(1) << 8 | c(2))
            }
            t => t.as_f64().map(|v| v as i64 as i32),
        }
    };
    let num = |k: &str, d: f64| o.and_then(|o| o.get(k)).and_then(Tag::as_f64).unwrap_or(d);
    match name {
        "block" | "block_marker" | "falling_dust" | "dust_pillar" | "block_crumble" => {
            let st = match o?.get("block_state")? {
                Tag::String(s) => atomic_data::block_state::parse_block_state(s).ok()?,
                t => super::entity_nbt::block_state_from_nbt(t.as_compound()?)?,
            };
            w.write_varint(st as i32);
        }
        "dust" => {
            w.write_i32(color("color")?);
            w.write_f32(num("scale", 1.0) as f32);
        }
        "dust_color_transition" => {
            w.write_i32(color("from_color")?);
            w.write_i32(color("to_color")?);
            w.write_f32(num("scale", 1.0) as f32);
        }
        "entity_effect" | "tinted_leaves" => w.write_i32(color("color")?),
        "item" => {
            let i = match o?.get("item")? {
                Tag::String(s) => super::cmd_items::parse_item_arg(s).ok()?,
                t => super::cmd_data::item_from_nbt(t.as_compound()?)?,
            };
            write_slot(&mut w, i);
        }
        "sculk_charge" => w.write_f32(num("roll", 0.0) as f32),
        "shriek" => w.write_varint(num("delay", 0.0) as i32),
        "vibration" | "trail" => return None,
        _ => {}
    }
    Some(w.into_bytes())
}

pub fn particle_exists(name: &str) -> bool {
    PARTICLES.contains(&name)
}

/// `minecraft:particle_type` in registry order.
pub const PARTICLES: [&str; 114] = [
    "angry_villager", "block", "block_marker", "bubble", "cloud", "crit", "damage_indicator", "dragon_breath", "dripping_lava",
    "falling_lava", "landing_lava", "dripping_water", "falling_water", "dust", "dust_color_transition", "effect", "elder_guardian",
    "enchanted_hit", "enchant", "end_rod", "entity_effect", "explosion_emitter", "explosion", "gust", "small_gust", "gust_emitter_large",
    "gust_emitter_small", "sonic_boom", "falling_dust", "firework", "fishing", "flame", "infested", "cherry_leaves", "pale_oak_leaves",
    "tinted_leaves", "sculk_soul", "sculk_charge", "sculk_charge_pop", "soul_fire_flame", "soul", "flash", "happy_villager", "composter",
    "heart", "instant_effect", "item", "vibration", "trail", "item_slime", "item_cobweb", "item_snowball", "large_smoke", "lava", "mycelium",
    "note", "poof", "portal", "rain", "smoke", "white_smoke", "sneeze", "spit", "squid_ink", "sweep_attack", "totem_of_undying",
    "underwater", "splash", "witch", "bubble_pop", "current_down", "bubble_column_up", "nautilus", "dolphin", "campfire_cosy_smoke",
    "campfire_signal_smoke", "dripping_honey", "falling_honey", "landing_honey", "falling_nectar", "falling_spore_blossom", "ash",
    "crimson_spore", "warped_spore", "spore_blossom_air", "dripping_obsidian_tear", "falling_obsidian_tear", "landing_obsidian_tear",
    "reverse_portal", "white_ash", "small_flame", "snowflake", "dripping_dripstone_lava", "falling_dripstone_lava",
    "dripping_dripstone_water", "falling_dripstone_water", "glow_squid_ink", "glow", "wax_on", "wax_off", "electric_spark", "scrape",
    "shriek", "egg_crack", "dust_plume", "trial_spawner_detection", "trial_spawner_detection_ominous", "vault_connection", "dust_pillar",
    "ominous_spawning", "raid_omen", "trial_omen", "block_crumble", "firefly",
];

impl TenantRuntime {
    /// False when `root` is not one of these commands.
    pub(crate) fn admin_command(&self, g: &mut TenantInner, eid: i32, line: &str, root: &str, a: &[&str], interner: &SectionInterner) -> bool {
        let src = self.player_source(g, eid);
        let mut c = Cmd { rt: self, g, eid, src, line, why: None };
        let done = match root {
            "random" => c.random(a),
            "tag" => c.tag(a),
            "spawnpoint" => c.spawnpoint(a),
            "setworldspawn" => c.setworldspawn(a),
            "seed" if a.is_empty() => {
                let seed = c.g.source_for(c.src.dim).seed as i64;
                c.g.result = Some(seed as i32);
                c.ok("commands.seed.success", vec![Text::copy_on_click(&seed.to_string())], false)
            }
            "list" => c.list_players(a),
            "msg" | "tell" | "w" => c.message(a),
            "teammsg" | "tm" => c.team_message(a),
            "me" => c.emote(a),
            "tellraw" => c.tellraw(a),
            "title" => c.title(a),
            "playsound" => c.playsound(a),
            "stopsound" => c.stopsound(a),
            "particle" => c.particle(a),
            "worldborder" => c.border(a),
            "bossbar" => c.bossbar(a),
            "team" => c.team(a),
            "forceload" => c.forceload(a),
            "spreadplayers" => c.spreadplayers(a),
            "rotate" => c.rotate(a),
            "ride" => c.ride(a, interner),
            "trigger" => c.trigger(a),
            "defaultgamemode" => c.defaultgamemode(a),
            "whitelist" | "op" | "deop" | "ban" | "pardon" | "banlist" | "kick" => c.access(root, a),
            "save-all" => {
                c.ok("commands.save.saving", vec![], false);
                c.g.survival_dirty = true;
                c.ok("commands.save.success", vec![], true)
            }
            "setidletimeout" => match a {
                [v] => v.parse::<i32>().ok().filter(|v| *v >= 0).and_then(|v| {
                    c.g.state.idle_timeout = v;
                    if v > 0 {
                        c.ok("commands.setidletimeout.success", vec![n(v)], true)
                    } else {
                        c.ok("commands.setidletimeout.success.disabled", vec![], true)
                    }
                }),
                _ => None,
            },
            _ => return false,
        };
        if done.is_none() {
            if let Some(why) = c.why.take() {
                self.cmd_failure(g, eid, why);
                return true;
            }
            // Block positions take whole numbers.
            let decimal = a.iter().find(|t| matches!(root, "spawnpoint" | "setworldspawn") && t.contains('.') && t.parse::<f64>().is_ok());
            let (msg, at) = match decimal {
                Some(t) => (Text::tr("parsing.int.invalid", vec![Text::lit(*t)]), line.find(t).unwrap_or(line.len())),
                None => (Text::tr("command.unknown.command", vec![]), line.len()),
            };
            self.cmd_failure(g, eid, syntax_error(msg, line, at));
        }
        true
    }

    /// `Entity.addTag` and `removeTag`
    pub(crate) fn change_tag(&self, g: &mut TenantInner, e: &EntityView, name: &str, add: bool) -> bool {
        let change = |tags: &mut Vec<String>| {
            let has = tags.iter().any(|x| x == name);
            if has == add || add && tags.len() >= 1024 {
                return false;
            }
            if add {
                tags.push(name.to_string());
            } else {
                tags.retain(|x| x != name);
            }
            true
        };
        match e.kind {
            EntityKind::Player => g.players.get_mut(&e.eid).is_some_and(|p| change(&mut p.tags)),
            EntityKind::Mob => g.mobs.iter_mut().find(|m| m.entity_id == e.eid).is_some_and(|m| change(&mut m.ext_mut().tags)),
            _ => {
                let mut tags = e.tags.clone();
                let done = change(&mut tags);
                if done {
                    let x = g.extras.entry(e.eid).or_default();
                    x.put("Tags", Tag::List(tags.into_iter().map(Tag::String).collect()));
                }
                done
            }
        }
    }

    /// World border ticking and its damage (`LivingEntity.baseTick`).
    pub(crate) fn tick_border(&self, g: &mut TenantInner) {
        if g.state.border.is_none() && g.worlds.more.iter().all(|r| r.border.is_none()) {
            return;
        }
        let out: Vec<(i32, f32)> = g
            .players
            .values()
            .filter(|p| p.gamemode != 1 && p.gamemode != 3 && !p.vitals.is_dead)
            .filter_map(|p| {
                let b = g.border(p.dimension)?;
                let d = b.distance(p.x, p.z) + b.buffer;
                (d < 0.0 && b.damage > 0.0).then(|| (p.entity_id, (-d * b.damage).floor().max(1.0) as f32))
            })
            .collect();
        for (e, dmg) in out {
            self.damage_player_locked(g, e, dmg, super::living::damage_id("outside_border"), None);
        }
    }

    /// Teams, boss bars and the border for a player who just joined.
    /// `execute store ... bossbar`
    pub(crate) fn set_bar(&self, g: &mut TenantInner, id: &str, v: i32, max: bool) {
        let comp = self.compression();
        let Some(b) = g.state.bars.iter_mut().find(|b| b.id == id) else { return };
        if max {
            b.max = v;
        } else {
            b.value = v;
        }
        let (pkt, who) = (b.packet(2, comp), b.players.clone());
        if b.visible {
            for p in g.players.values().filter(|p| who.contains(&p.uuid)) {
                let _ = p.tx.try_send(pkt.clone());
            }
        }
        g.survival_dirty = true;
    }

    pub(crate) fn join_state_packets(&self, g: &TenantInner, uuid: Uuid) -> Vec<bytes::Bytes> {
        let comp = self.compression();
        let mut out: Vec<bytes::Bytes> = g.state.teams.iter().map(|t| t.packet(0, &t.members, comp)).collect();
        out.extend(g.state.bars.iter().filter(|b| b.visible && b.players.contains(&uuid)).map(|b| b.packet(0, comp)));
        out.extend(g.scoreboard.join_packets(comp));
        out
    }
}

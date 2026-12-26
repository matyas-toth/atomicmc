//! `/place`, `/locate` (vanilla `PlaceCommand`, `LocateCommand`).

use super::args::{parse_block_pos, Source};
use super::commands::syntax_error;
use crate::tenant::{TenantInner, TenantRuntime};
use atomic_protocol::text::Text;
use atomic_protocol::types::BlockPos;
use atomic_world::live;
use atomic_world::section::SectionInterner;
use atomic_world::worldgen::template::{Mirror, Rotation};
use atomic_world::worldgen::{biome, data};

fn n(v: impl atomic_protocol::text::Arg) -> Text {
    v.text()
}

fn bare(s: &str) -> &str {
    s.strip_prefix("minecraft:").unwrap_or(s)
}

impl TenantRuntime {
    /// False when `root` is not one of these commands.
    pub(crate) fn place_command(&self, g: &mut TenantInner, eid: i32, line: &str, root: &str, a: &[&str], interner: &SectionInterner) -> bool {
        let src = self.player_source(g, eid);
        let done = match root {
            "place" => self.cmd_place(g, eid, &src, a, interner),
            "locate" => self.cmd_locate(g, eid, &src, line, a),
            _ => return false,
        };
        if done.is_none() {
            self.cmd_failure(g, eid, syntax_error(Text::tr("command.unknown.command", vec![]), line, line.len()));
        }
        true
    }

    fn cmd_place(&self, g: &mut TenantInner, eid: i32, src: &Source, a: &[&str], interner: &SectionInterner) -> Option<()> {
        let [kind @ ("feature" | "structure" | "template"), name, rest @ ..] = a else { return None };
        let name = bare(name);
        let at = match rest {
            [] => (src.pos.0.floor() as i32, src.pos.1.floor() as i32, src.pos.2.floor() as i32),
            [x, y, z, ..] => parse_block_pos(&[x, y, z], src)?,
            _ => return None,
        };
        let pos = BlockPos::new(at.0, at.1, at.2);
        let dir = match *kind {
            "feature" => "worldgen/configured_feature",
            "structure" => "worldgen/structure",
            _ => "",
        };
        let known = (!dir.is_empty()).then(|| data::list(dir).into_iter().map(|e| e.0).find(|e| *e == name));
        if let Some(None) = known {
            let msg = if *kind == "feature" { "commands.place.feature.invalid" } else { "commands.place.structure.invalid" };
            self.cmd_failure(g, eid, Text::tr(msg, vec![n(format!("minecraft:{name}"))]));
            return Some(());
        }
        let turned = |s: Option<&&str>| match s.copied() {
            None | Some("none") => Some(Rotation::None),
            Some("clockwise_90") => Some(Rotation::Cw90),
            Some("180") => Some(Rotation::Cw180),
            Some("counterclockwise_90") => Some(Rotation::Ccw90),
            _ => None,
        };
        let mirrored = |s: Option<&&str>| match s.copied() {
            None | Some("none") => Some(Mirror::None),
            Some("left_right") => Some(Mirror::LeftRight),
            Some("front_back") => Some(Mirror::FrontBack),
            _ => None,
        };
        let (rotation, mirror) = (turned(rest.get(3))?, mirrored(rest.get(4))?);
        let extra = self.world_act(g, src.dim, interner, |w, cx| match *kind {
            "feature" => {
                let (ok, extra) = live::place_feature(w, cx, known.flatten().unwrap_or(""), pos);
                ok.then_some(extra)
            }
            "structure" => live::place_structure(w, cx, name, pos),
            _ => live::place_template(w, cx, name, pos, rotation, mirror, 0),
        });
        let Some(extra) = extra else {
            let (key, args) = match *kind {
                "feature" => ("commands.place.feature.failed", vec![]),
                "structure" => ("commands.place.structure.failed", vec![]),
                _ => ("commands.place.template.invalid", vec![n(format!("minecraft:{name}"))]),
            };
            self.cmd_failure(g, eid, Text::tr(key, args));
            return Some(());
        };
        self.adopt_placed(g, src.dim, extra);
        let args = vec![n(format!("minecraft:{name}")), n(pos.x), n(pos.y), n(pos.z)];
        self.cmd_success(g, eid, Text::tr(format!("commands.place.{kind}.success"), args), true);
        Some(())
    }

    fn cmd_locate(&self, g: &mut TenantInner, eid: i32, src: &Source, line: &str, a: &[&str]) -> Option<()> {
        let [kind @ ("structure" | "biome" | "poi"), name] = a else { return None };
        let at = BlockPos::new(src.pos.0.floor() as i32, src.pos.1.floor() as i32, src.pos.2.floor() as i32);
        let (tag, bare_name) = match name.strip_prefix('#') {
            Some(t) => (true, bare(t)),
            None => (false, bare(name)),
        };
        let shown = format!("{}minecraft:{bare_name}", if tag { "#" } else { "" });
        let dir = if *kind == "biome" { "worldgen/biome" } else { "worldgen/structure" };
        let wanted: Vec<&'static str> = if tag {
            data::tag_entries(dir, bare_name)
        } else {
            data::list(dir).into_iter().map(|e| e.0).filter(|e| *e == bare_name).collect()
        };
        let fail = |rt: &Self, g: &mut TenantInner, key: &str| {
            rt.cmd_failure(g, eid, Text::tr(format!("commands.locate.{kind}.{key}"), vec![n(&shown)]));
            Some(())
        };
        if *kind == "poi" {
            return fail(self, g, "not_found");
        }
        if wanted.is_empty() {
            if *kind == "biome" {
                let what = if tag { "argument.resource_tag.not_found" } else { "argument.resource.not_found" };
                let msg = Text::tr(what, vec![n(format!("minecraft:{bare_name}")), n("minecraft:worldgen/biome")]);
                self.cmd_failure(g, eid, syntax_error(msg, line, line.len()));
                return Some(());
            }
            return fail(self, g, "invalid");
        }
        g.world_for_mut(src.dim);
        let w = g.world_for(src.dim)?;
        let found = if *kind == "biome" {
            let ids: Vec<u8> = wanted.iter().map(|b| biome::biome_id(b)).collect();
            live::locate_biome(w, at, &ids).map(|(p, b)| (p, biome::biome_name(b)))
        } else {
            w.source.generator().and_then(|s| s.structures.locate(s, &wanted, at.x, at.z, 100))
        };
        let Some((p, found)) = found else { return fail(self, g, "not_found") };
        let d = [(p.x - at.x) as f64, (p.y - at.y) as f64, (p.z - at.z) as f64];
        let (dist, y) = if *kind == "biome" {
            (((d[0] * d[0] + d[1] * d[1] + d[2] * d[2]) as f32).sqrt().floor() as i32, p.y.to_string())
        } else {
            ((d[0].hypot(d[2]) as f32).floor() as i32, "~".to_string())
        };
        let element = if tag { format!("{shown} (minecraft:{found})") } else { shown.clone() };
        let coords = Text::tr("chat.square_brackets", vec![Text::tr("chat.coordinates", vec![n(p.x), n(&y), n(p.z)])])
            .color("green")
            .suggest(&format!("/tp @s {} {y} {}", p.x, p.z))
            .hover_text(&Text::tr("chat.coordinates.tooltip", vec![]));
        self.cmd_success(g, eid, Text::tr(format!("commands.locate.{kind}.success"), vec![n(element), coords, n(dist)]), false);
        Some(())
    }
}

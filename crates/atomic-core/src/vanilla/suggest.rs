//! What a server proposes while a command is being typed (`listSuggestions` of the argument types and
//! the suggestion providers of the commands).

use super::brigadier::{children, next, tree, Hint, Kind, Node, Reader, Step, What, COLORS, GAMEMODES, OPTIONS};
use super::cmd_entity::Want;
use crate::tenant::{TenantInner, TenantRuntime};
use atomic_data::generated::tags::{BLOCK_TAG_NAMES, ENTITY_TAG_NAMES, ITEM_TAG_NAMES};
use atomic_protocol::ids::play_cb;
use atomic_protocol::text::Text;
use atomic_protocol::types::build_packet;
use atomic_world::vdata;
use atomic_world::worldgen::data as worldgen;
use std::borrow::Cow;
use std::cmp::Ordering;

/// `Suggestion`; all of them reach to the end of the line.
struct One {
    at: usize,
    text: String,
    number: Option<i32>,
    tip: Option<Text>,
}

/// `SuggestionsBuilder`
struct Found<'a> {
    line: &'a str,
    at: usize,
    l: Vec<One>,
}

/// `SharedSuggestionProvider.matchesSubStr`
fn fits(input: &str, s: &str) -> bool {
    let mut i = 0;
    while !s[i..].starts_with(input) {
        match s[i..].find(['.', '_', '/']) {
            Some(k) => i += k + 1,
            None => return false,
        }
    }
    true
}

impl Found<'_> {
    fn rest(&self) -> &str {
        &self.line[self.at..]
    }

    fn put(&mut self, text: impl Into<String>, tip: Option<Text>) {
        let text = text.into();
        if text != self.rest() {
            self.l.push(One { at: self.at, text, number: None, tip });
        }
    }

    fn sign(&mut self, c: &str) {
        self.put(c, None);
    }

    /// `SharedSuggestionProvider.suggest`
    fn any<S: AsRef<str>>(&mut self, l: impl IntoIterator<Item = S>) {
        let typed = self.rest().to_lowercase();
        for s in l {
            if fits(&typed, &s.as_ref().to_lowercase()) {
                self.put(s.as_ref(), None);
            }
        }
    }

    /// `SharedSuggestionProvider.suggestResource`; names without a namespace are of the game.
    fn ids<S: AsRef<str>>(&mut self, prefix: &str, l: impl IntoIterator<Item = S>) {
        self.told(prefix, "", l.into_iter().map(|s| (s, None)));
    }

    fn told<S: AsRef<str>>(&mut self, prefix: &str, suffix: &str, l: impl IntoIterator<Item = (S, Option<Text>)>) {
        let typed = self.rest().to_lowercase();
        let typed = if typed.is_empty() || prefix.is_empty() {
            Some(typed)
        } else {
            let n = typed.bytes().zip(prefix.bytes()).take_while(|(a, b)| a == b).count();
            (n > 0).then(|| typed[n..].to_string())
        };
        let Some(typed) = typed else { return };
        for (s, tip) in l {
            let s = s.as_ref();
            let (space, path) = s.split_once(':').unwrap_or(("minecraft", s));
            let whole = format!("{space}:{path}");
            let ok = if typed.contains(':') { fits(&typed, &whole) } else { fits(&typed, space) || space == "minecraft" && fits(&typed, path) };
            if ok {
                self.put(format!("{prefix}{whole}{suffix}"), tip);
            }
        }
    }

    /// `suggestCoordinates` and `suggest2DCoordinates`
    fn coordinates(&mut self, n: usize, ints: bool) {
        let typed = self.rest().to_string();
        let c = if typed.starts_with('^') { "^" } else { "~" };
        let mut parts: Vec<&str> = typed.split(' ').collect();
        while parts.last().is_some_and(|p| p.is_empty()) {
            parts.pop();
        }
        if parts.len() >= n {
            return;
        }
        let have = parts.len();
        parts.resize(n, c);
        let all = parts.join(" ");
        let k = Kind { parser: if n == 2 { if ints { "column_pos" } else { "vec2" } } else if ints { "block_pos" } else { "vec3" }, ..Default::default() };
        if (Reader { s: &all, ..Default::default() }).argument(&k).is_err() {
            return;
        }
        let from = if have == 0 { 1 } else { have + 1 };
        self.any((from..=n).map(|k| parts[..k].join(" ")).collect::<Vec<_>>());
    }
}

/// `StringArgumentType.escapeIfRequired`
fn quoted(s: &str) -> String {
    let plain = s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '+'));
    if plain { s.into() } else { format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\"")) }
}

fn below(dir: &str) -> Vec<Cow<'static, str>> {
    vdata::list(dir).into_iter().map(|n| Cow::from(n.trim_start_matches('/'))).collect()
}

fn generated(dir: &str) -> Vec<Cow<'static, str>> {
    worldgen::list(dir).into_iter().map(|e| Cow::from(e.0)).collect()
}

/// `PoiTypes`
pub(super) const POIS: [&str; 21] = [
    "armorer", "butcher", "cartographer", "cleric", "farmer", "fisherman", "fletcher", "leatherworker", "librarian", "mason", "shepherd", "toolsmith",
    "weaponsmith", "home", "meeting", "beehive", "bee_nest", "nether_portal", "lodestone", "test_instance", "lightning_rod",
];

/// Everything in a registry (`HolderLookup.listElementIds`).
fn elements(registry: &str) -> Vec<Cow<'static, str>> {
    let l = |it: &mut dyn Iterator<Item = &'static str>| it.map(Cow::from).collect();
    match registry {
        "item" => l(&mut atomic_data::ITEMS.iter().map(|d| d.name)),
        "block" => l(&mut atomic_data::BLOCKS.iter().map(|d| d.name)),
        "entity_type" => l(&mut atomic_data::ENTITY_TYPES.iter().map(|d| d.name)),
        "mob_effect" => l(&mut atomic_data::STATUS_EFFECTS.iter().map(|d| d.name)),
        "enchantment" => l(&mut atomic_data::ENCHANTMENTS.iter().map(|d| d.name)),
        "attribute" => l(&mut super::attributes::ATTRIBUTES.iter().map(|d| d.0)),
        "damage_type" => l(&mut super::damage_data::DAMAGE_SEMANTICS.iter().map(|d| d.0)),
        "particle_type" => l(&mut super::cmd_admin::PARTICLES.iter().copied()),
        "recipe" => l(&mut super::recipes::names().into_iter()),
        "advancement" => l(&mut super::advancements::names().into_iter()),
        "point_of_interest_type" => l(&mut POIS.iter().copied()),
        "loot_table" => below("loot_table"),
        "dialog" => l(&mut ["custom_options", "quick_actions", "server_links"].into_iter()),
        r if r.starts_with("worldgen/") => generated(r),
        r => atomic_protocol::shared::registry_names(r).iter().map(|n| Cow::from(n.as_str())).collect(),
    }
}

/// `HolderLookup.listTagIds`
fn tags(registry: &str) -> Vec<Cow<'static, str>> {
    let l = |t: &'static [(&'static str, u16)]| t.iter().map(|t| Cow::from(t.0)).collect();
    match registry {
        "item" => l(&ITEM_TAG_NAMES),
        "block" => l(&BLOCK_TAG_NAMES),
        "entity_type" => l(&ENTITY_TAG_NAMES),
        "enchantment" => below("tags/enchantment"),
        "point_of_interest_type" => ["acquirable_job_site", "bee_home", "village"].map(Cow::from).to_vec(),
        r if r.starts_with("worldgen/") => generated(&format!("tags/{r}")),
        _ => Vec::new(),
    }
}

fn criteria() -> Vec<String> {
    let mut l: Vec<String> =
        ["dummy", "trigger", "deathCount", "playerKillCount", "totalKillCount", "health", "food", "air", "armor", "xp", "level"].map(String::from).to_vec();
    for c in &COLORS[..16] {
        l.push(format!("teamkill.{c}"));
        l.push(format!("killedByTeam.{c}"));
    }
    let mut kind = |k: &str, names: &mut dyn Iterator<Item = &'static str>| l.extend(names.map(|n| format!("minecraft.{k}:minecraft.{n}")));
    kind("mined", &mut atomic_data::BLOCKS.iter().map(|d| d.name));
    for k in ["crafted", "used", "broken", "picked_up", "dropped"] {
        kind(k, &mut atomic_data::ITEMS.iter().map(|d| d.name));
    }
    for k in ["killed", "killed_by"] {
        kind(k, &mut atomic_data::ENTITY_TYPES.iter().map(|d| d.name));
    }
    kind("custom", &mut super::stats::CUSTOM_STATS.iter().copied());
    l
}

/// `SlotRanges`, those for one slot only or all.
fn slot_names(one: bool) -> Vec<String> {
    let mut l = Vec::new();
    for (name, n, every) in [
        ("container", 54, true),
        ("hotbar", 9, true),
        ("inventory", 27, true),
        ("enderchest", 27, true),
        ("villager", 8, true),
        ("horse", 15, true),
        ("player.crafting", 4, true),
    ] {
        l.extend((0..n).map(|i| format!("{name}.{i}")));
        if every && !one {
            l.push(format!("{name}.*"));
        }
    }
    let more = ["contents", "weapon", "weapon.mainhand", "weapon.offhand", "armor.head", "armor.chest", "armor.legs", "armor.feet", "armor.body", "saddle", "horse.chest", "player.cursor"];
    l.extend(more.map(String::from));
    if !one {
        l.extend(["weapon.*", "armor.*"].map(String::from));
    }
    l
}

/// Properties of a block and what they may be.
fn properties(state: u16) -> Vec<(&'static str, &'static [&'static str])> {
    atomic_data::block_state::block_properties(atomic_data::state_to_block_id(state)).map(|p| (p.name, p.values)).collect()
}

fn has_block_entity(state: u16) -> bool {
    atomic_world::wire::block_entity_type(state).is_some()
}

impl TenantRuntime {
    /// `handleCustomCommandSuggestions`
    pub fn handle_suggestions(&self, eid: i32, id: i32, line: &str) {
        let g = &mut *self.inner.lock();
        if self.typed_suggestions(g, eid, id, line) {
            return;
        }
        let Some(p) = g.players.get(&eid) else { return };
        // Where there are ranks, every command is checked by itself.
        let managed = g.home.is_some();
        let op = managed || g.is_op(&p.username);
        let skip = line.starts_with('/') as usize;
        let (node, at, steps) = next(line, skip, op);
        let at = at.min(line.len());
        let mut f = Found { line, at, l: Vec::new() };
        let t = tree(op);
        if t.is_empty() {
            return;
        }
        if managed && node != 0 && line[skip..].split(' ').next().is_some_and(|root| !g.allows_command(eid, root.trim_start_matches("minecraft:"))) {
            return;
        }
        for c in children(t, node) {
            if managed && node == 0 && matches!(&c.what, What::Literal(l) if !g.allows_command(eid, l)) {
                continue;
            }
            // Commands go by their full names, too.
            if let (0, What::Literal(l)) = (node, &c.what) {
                let whole = format!("minecraft:{l}");
                if !matches!(l.as_str(), "about" | "ver") && whole.starts_with(&f.rest().to_lowercase()) {
                    f.put(whole, None);
                }
            }
            self.suggest_node(g, eid, c, &steps, t, &mut f);
        }
        // Suggestions.create
        let Some(start) = f.l.iter().map(|o| o.at).min() else { return };
        for o in &mut f.l {
            if o.at > start {
                o.text.insert_str(0, &line[start..o.at]);
                o.number = None;
            }
        }
        f.l.sort_by(|a, b| match (a.number, b.number) {
            (Some(x), Some(y)) => x.cmp(&y),
            _ => ignoring_case(&a.text, &b.text),
        });
        f.l.dedup_by(|b, a| a.text == b.text);
        f.l.truncate(1000);
        let units = |s: &str| s.encode_utf16().count() as i32;
        let pkt = build_packet(play_cb::COMMAND_SUGGESTIONS, self.compression(), |w| {
            w.write_varint(id);
            w.write_varint(units(&line[..start]));
            w.write_varint(units(&line[start..]));
            w.write_varint(f.l.len() as i32);
            for o in &f.l {
                w.write_str(&o.text);
                w.write_bool(o.tip.is_some());
                if let Some(t) = &o.tip {
                    t.write_nbt(w);
                }
            }
        });
        if let Some(p) = g.players.get(&eid) {
            let _ = p.tx.try_send(pkt);
        }
    }

    fn suggest_node(&self, g: &mut TenantInner, eid: i32, n: &Node, steps: &[Step], t: &'static [Node], f: &mut Found) {
        let k = match &n.what {
            What::Literal(l) => {
                if l.to_lowercase().starts_with(&f.rest().to_lowercase()) {
                    f.put(l.as_str(), None);
                }
                return;
            }
            What::Argument(k) => k,
            What::Root => return,
        };
        if !k.provider.is_empty() {
            return self.suggest_special(g, eid, k, steps, t, f);
        }
        match k.parser {
            "bool" => {
                let typed = f.rest().to_lowercase();
                ["true", "false"].into_iter().filter(|b| b.starts_with(&typed)).for_each(|b| f.sign(b));
            }
            "entity" => self.suggest_selector(g, eid, f),
            "game_profile" => self.suggest_selector(g, eid, f),
            "block_pos" | "vec3" => f.coordinates(3, k.parser == "block_pos"),
            "column_pos" | "vec2" => f.coordinates(2, k.parser == "column_pos"),
            "color" => {
                // ChatFormatting.getNames(true, false)
                f.any(COLORS);
            }
            "hex_color" => f.any(["F00", "FF0000"]),
            "entity_anchor" => f.any(["feet", "eyes"]),
            "gamemode" => f.any(GAMEMODES),
            "template_mirror" => f.any(["none", "left_right", "front_back"]),
            "template_rotation" => f.any(["none", "clockwise_90", "180", "counterclockwise_90"]),
            "heightmap" => f.any(["world_surface", "ocean_floor", "motion_blocking", "motion_blocking_no_leaves"]),
            "dimension" => f.ids("", ["overworld", "the_nether", "the_end"]),
            "operation" => f.any(["=", "+=", "-=", "*=", "/=", "%=", "<", ">", "><"]),
            "scoreboard_slot" => {
                let teams = COLORS[..16].iter().map(|c| format!("sidebar.team.{c}"));
                f.any(["list", "sidebar", "below_name"].map(String::from).into_iter().chain(teams));
            }
            "objective" => f.any(g.scoreboard.objectives.iter().map(|o| o.name.clone()).collect::<Vec<_>>()),
            "objective_criteria" => f.any(criteria()),
            "team" => f.any(g.state.teams.iter().map(|t| t.name.clone()).collect::<Vec<_>>()),
            "item_slot" | "item_slots" => f.any(slot_names(k.parser == "item_slot")),
            "particle" => f.ids("", elements("particle_type")),
            "time" => {
                let mut r = Reader { s: f.rest(), ..Default::default() };
                let digits = r.take(|c| c.is_ascii_digit() || matches!(c, '.' | '-')).to_string();
                if digits.parse::<f32>().is_ok() {
                    let from = f.at;
                    f.at += digits.len();
                    f.any(["d", "s", "t", ""]);
                    f.at = from;
                }
            }
            "resource" | "resource_key" | "resource_selector" => f.ids("", elements(k.registry.trim_start_matches("minecraft:"))),
            "resource_or_tag" | "resource_or_tag_key" => {
                let r = k.registry.trim_start_matches("minecraft:");
                f.ids("#", tags(r));
                f.ids("", elements(r));
            }
            "loot_table" => f.ids("", elements("loot_table")),
            "dialog" => f.ids("", elements("dialog")),
            "block_state" | "block_predicate" => suggest_block(f, k.parser == "block_predicate"),
            "item_stack" => suggest_item(f),
            "item_predicate" => suggest_item_predicate(f),
            _ => {}
        }
    }

    /// `EntityArgument.listSuggestions`
    fn suggest_selector(&self, g: &TenantInner, eid: i32, f: &mut Found) {
        let from = f.at;
        let mut r = Reader { s: f.line, i: from, ..Default::default() };
        let _ = r.selector();
        let mut names: Vec<(u128, String)> = g.players.values().map(|p| (p.entity_id as u128, p.username.clone())).collect();
        names.sort();
        let players = |f: &mut Found| f.any(names.iter().map(|n| n.1.clone()));
        let kinds = |f: &mut Found| {
            for (s, what) in [
                ("@p", "nearestPlayer"),
                ("@a", "allPlayers"),
                ("@r", "randomPlayer"),
                ("@s", "self"),
                ("@e", "allEntities"),
                ("@n", "nearestEntity"),
            ] {
                f.put(s, Some(Text::tr(format!("argument.entity.selector.{what}"), vec![])));
            }
        };
        let _ = eid;
        f.at = r.i;
        match r.hint.clone() {
            Hint::NameOrSelector => {
                players(f);
                kinds(f);
            }
            Hint::Name(at) => {
                f.at = at;
                players(f);
            }
            Hint::Selector => {
                f.at = r.i - 1;
                kinds(f);
            }
            Hint::OpenOptions => f.sign("["),
            Hint::Option => {
                let typed = f.rest().to_lowercase();
                for o in OPTIONS.iter().filter(|o| r.usable(o) && o.starts_with(&typed)) {
                    f.put(format!("{o}="), Some(Text::tr(format!("argument.entity.options.{o}.description"), vec![])));
                }
            }
            Hint::NextOption => {
                f.sign(",");
                f.sign("]");
            }
            Hint::Sort => f.any(["nearest", "furthest", "random", "arbitrary"]),
            Hint::GameMode => {
                let typed = f.rest().to_lowercase();
                let (mut plain, mut turned, mut s) = (r.given.get("gamemode") != Some(&true), true, typed.as_str());
                if let Some(t) = typed.strip_prefix('!') {
                    (plain, s) = (false, t);
                } else if !typed.is_empty() {
                    turned = false;
                }
                for m in GAMEMODES.into_iter().filter(|m| m.starts_with(s)) {
                    if turned {
                        f.put(format!("!{m}"), None);
                    }
                    if plain {
                        f.sign(m);
                    }
                }
            }
            Hint::Type => {
                f.ids("!", elements("entity_type"));
                f.ids("!#", tags("entity_type"));
                if !r.not_type {
                    f.ids("", elements("entity_type"));
                    f.ids("#", tags("entity_type"));
                }
            }
            _ => {}
        }
        f.at = from;
    }

    /// The providers commands bring along.
    fn suggest_special(&self, g: &mut TenantInner, eid: i32, k: &Kind, steps: &[Step], t: &'static [Node], f: &mut Found) {
        match k.provider.as_str() {
            "summonable_entities" => {
                let l = atomic_data::ENTITY_TYPES.iter().map(|d| d.name).filter(|n| !matches!(*n, "player" | "fishing_bobber"));
                return f.told("", "", l.map(|n| (n, Some(Text::tr(format!("entity.minecraft.{n}"), vec![])))));
            }
            "available_sounds" => return f.ids("", atomic_data::sound_event_names()),
            _ => {}
        }
        let line = f.line;
        let word = |s: &Step| line[s.from..s.to].to_string();
        let root = steps.first().map(word).unwrap_or_default();
        let root = root.trim_start_matches("minecraft:");
        let last = steps.last().map(word).unwrap_or_default();
        let given = |name: &str| steps.iter().find(|s| matches!(&t[s.node].what, What::Argument(k) if k.name == name)).map(word);
        let src = self.player_source(g, eid);
        match (root, k.name.as_str()) {
            _ if k.parser == "score_holder" => self.suggest_selector(g, eid, f),
            _ if last == "storage" => f.ids("", g.state.storage.iter().map(|s| s.0.clone()).collect::<Vec<_>>()),
            ("advancement", "criterion") => {
                let l = given("advancement").map(|a| super::advancements::criteria_of(a.trim_start_matches("minecraft:"))).unwrap_or_default();
                f.any(l);
            }
            ("attribute", _) => {
                let who = given("target").and_then(|w| self.targets(g, &src, &w, Want::SingleEntity).ok()).and_then(|l| l.first().map(|e| e.eid));
                let a = given("attribute").and_then(|a| super::attributes::attr_id(a.trim_start_matches("minecraft:")));
                if let (Some(who), Some(a)) = (who, a) {
                    f.ids("", self.modifier_ids(g, who, a));
                }
            }
            ("bossbar" | "execute", "id") => f.ids("", g.state.bars.iter().map(|b| b.id.clone()).collect::<Vec<_>>()),
            ("datapack", _) if last == "enable" => f.any(Self::packs_off(g).iter().map(|p| quoted(p))),
            ("datapack", _) => f.any(g.state.packs.selected().iter().map(|p| quoted(p))),
            ("schedule", _) if last == "clear" => f.any(g.state.timers.iter().map(|t| &t.1)),
            _ if last == "function" => {
                f.ids("#", g.packs.tag_names());
                f.ids("", g.packs.names());
            }
            ("place", "template") => f.ids("", atomic_world::worldgen::template::names()),
            ("random", "sequence") => {
                let l = g.world_for(src.dim).map(|w| w.loot.save()).unwrap_or_default();
                f.any(l.into_iter().map(|s| super::brigadier::shown_id(&s.0)));
            }
            ("scoreboard", "objective") => {
                let Some(who) = given("targets").and_then(|w| self.score_holders(g, &src, &w).ok()) else { return };
                f.any(self.triggers(g, |o| who.iter().any(|w| g.scoreboard.locked(&w.0, o) != Some(false))));
            }
            ("trigger", _) => {
                let me = g.players.get(&eid).map(|p| p.username.clone()).unwrap_or_default();
                f.any(self.triggers(g, |o| g.scoreboard.locked(&me, o) == Some(false)));
            }
            ("tag", "name") => {
                let l = given("targets").and_then(|w| self.targets(g, &src, &w, Want::Entities).ok()).unwrap_or_default();
                f.any(l.into_iter().flat_map(|e| e.tags));
            }
            ("tick", "rate") => f.any(["20"]),
            ("tick", _) if last == "step" => f.any(["1t", "1s"]),
            ("tick", _) => f.any(["60s", "1d", "3d"]),
            ("op", _) => {
                let admins = g.home.as_ref().map(|h| h.layout.permissions.holders(crate::permissions::ADMIN));
                let has = |n: &str| admins.as_ref().map_or_else(|| g.is_op(n), |a| a.iter().any(|a| a.eq_ignore_ascii_case(n)));
                f.any(g.players.values().map(|p| p.username.clone()).filter(|n| !has(n)).collect::<Vec<_>>());
            }
            ("deop", _) if g.home.is_some() => {
                f.any(g.home.iter().flat_map(|h| h.layout.permissions.holders(crate::permissions::ADMIN)).collect::<Vec<_>>());
            }
            ("deop", _) if g.everybody_is_op() => f.any(g.players.values().map(|p| p.username.clone()).collect::<Vec<_>>()),
            ("deop", _) => f.any(g.access.ops.iter().map(|o| o.name.clone()).collect::<Vec<_>>()),
            ("pardon", _) => f.any(g.access.banned.iter().map(|o| o.name.clone()).collect::<Vec<_>>()),
            ("whitelist", _) if last == "add" => {
                let new = |n: &String| !g.access.whitelist.iter().any(|w| w.name == *n);
                f.any(g.players.values().map(|p| p.username.clone()).filter(new).collect::<Vec<_>>());
            }
            ("whitelist", _) => f.any(g.access.whitelist.iter().map(|w| w.name.clone()).collect::<Vec<_>>()),
            _ => {}
        }
    }

    fn triggers(&self, g: &TenantInner, ok: impl Fn(&str) -> bool) -> Vec<String> {
        g.scoreboard.objectives.iter().filter(|o| o.criteria == "trigger" && ok(&o.name)).map(|o| o.name.clone()).collect()
    }
}

/// `String.compareToIgnoreCase`
fn ignoring_case(a: &str, b: &str) -> Ordering {
    let fold = |s: &str| s.chars().flat_map(char::to_uppercase).flat_map(char::to_lowercase).collect::<String>();
    fold(a).cmp(&fold(b))
}

/// `BlockStateParser.fillSuggestions`
fn suggest_block(f: &mut Found, testing: bool) {
    let from = f.at;
    let mut r = Reader { s: f.line, i: from, ..Default::default() };
    let _ = r.block_parts(testing);
    f.at = r.i;
    let nothing = f.rest().is_empty();
    // The blocks of a tag
    let tagged = || -> Vec<u16> {
        worldgen::tag_entries("block", r.tag.trim_start_matches("minecraft:")).into_iter().filter_map(atomic_data::default_state_by_name).collect()
    };
    let value = |f: &mut Found, vals: &[&str]| {
        for v in vals {
            f.sign(v);
            if let (Some(o), Ok(n)) = (f.l.last_mut().filter(|o| o.text == *v), v.parse()) {
                o.number = Some(n);
            }
        }
    };
    match &r.hint {
        Hint::BlockOrTag => {
            f.ids("#", tags("block"));
            f.ids("", elements("block"));
        }
        Hint::Block => f.ids("", elements("block")),
        Hint::BlockTag => f.ids("#", tags("block")),
        Hint::OpenBlock if nothing => {
            let st = r.state.unwrap_or(0);
            if !properties(st).is_empty() {
                f.sign("[");
            }
            if has_block_entity(st) {
                f.sign("{");
            }
        }
        Hint::OpenTagged if nothing => {
            let l = tagged();
            if l.iter().any(|s| !properties(*s).is_empty()) {
                f.sign("[");
            }
            if l.iter().any(|s| has_block_entity(*s)) {
                f.sign("{");
            }
        }
        h @ (Hint::PropertyOrEnd | Hint::Property | Hint::AnyPropertyOrEnd | Hint::AnyProperty) => {
            if nothing && matches!(h, Hint::PropertyOrEnd | Hint::AnyPropertyOrEnd) {
                f.sign("]");
            }
            let typed = f.rest().to_lowercase();
            for s in r.state.map_or_else(tagged, |s| vec![s]) {
                for (p, _) in properties(s) {
                    if !r.seen.iter().any(|n| n == p) && p.starts_with(&typed) {
                        f.put(format!("{p}="), None);
                    }
                }
            }
        }
        Hint::Equals if nothing => f.sign("="),
        Hint::Value(name) => {
            if let Some(p) = r.state.and_then(|s| properties(s).into_iter().find(|p| p.0 == name)) {
                value(f, p.1);
            }
        }
        Hint::AnyValue(name) => {
            let mut more = false;
            for s in tagged() {
                let l = properties(s);
                if let Some(p) = l.iter().find(|p| p.0 == name) {
                    value(f, p.1);
                }
                more |= l.iter().any(|p| !r.seen.iter().any(|n| n == p.0));
            }
            if more {
                f.sign(",");
            }
            f.sign("]");
        }
        Hint::NextProperty if nothing => {
            f.sign("]");
            if r.seen.len() < r.state.map_or(0, |s| properties(s).len()) {
                f.sign(",");
            }
        }
        Hint::OpenNbt if nothing => {
            let any = r.state.map_or_else(|| tagged().into_iter().any(has_block_entity), has_block_entity);
            if any {
                f.sign("{");
            }
        }
        _ => {}
    }
    f.at = from;
}

fn component_names() -> impl Iterator<Item = &'static str> {
    atomic_data::DATA_COMPONENTS.into_iter().filter(|c| !matches!(*c, "creative_slot_lock" | "map_post_processing"))
}

/// `ItemParser.fillSuggestions`
fn suggest_item(f: &mut Found) {
    let from = f.at;
    let mut r = Reader { s: f.line, i: from, ..Default::default() };
    let _ = r.item_parts();
    f.at = r.i;
    let nothing = f.rest().is_empty();
    match r.hint {
        Hint::Item => f.ids("", elements("item")),
        Hint::OpenItem if nothing => f.sign("["),
        Hint::ComponentOrGone => {
            f.sign("!");
            f.told("", "=", component_names().map(|c| (c, None)));
        }
        Hint::Component => f.ids("", component_names()),
        Hint::Assign if nothing => f.sign("="),
        Hint::NextComponent if nothing => {
            f.sign(",");
            f.sign("]");
        }
        _ => {}
    }
    f.at = from;
}

/// `ComponentPredicateParser`: what an item is asked for.
fn suggest_item_predicate(f: &mut Found) {
    if !f.rest().contains('[') {
        f.ids("", elements("item"));
        f.ids("#", tags("item"));
        if f.rest().is_empty() {
            f.sign("*");
        }
    }
}

//! `chat_format`, `tab_format_top` and `tab_format_bottom`: text of the owner with places such as `{NAME}` in it.

use crate::permissions::{Place, styled};
use crate::tenant::{ConnectedPlayer, Home, TenantInner, TenantRuntime};
use atomic_plugin_api::{RankInfo, Text};
use atomic_protocol::ids::play_cb;
use atomic_protocol::types::build_packet;
use std::cell::OnceCell;
use std::sync::Arc;

pub const DEFAULT_CHAT: &str = "{PREFIX}{NAME}{SUFFIX}: {MESSAGE}";
/// What vanilla looks like. With this, lines are real chat messages for the client.
pub const VANILLA_CHAT: &str = "<{PREFIX}{NAME}{SUFFIX}> {MESSAGE}";

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Var {
    Prefix,
    Name,
    Suffix,
    Message,
    Rank,
    World,
    Instance,
    Service,
    Online,
    MaxPlayers,
    NetworkOnline,
    Ping,
    Tps,
}

pub(crate) const VARS: [(&str, Var); 13] = [
    ("PREFIX", Var::Prefix),
    ("NAME", Var::Name),
    ("SUFFIX", Var::Suffix),
    ("MESSAGE", Var::Message),
    ("RANK", Var::Rank),
    ("WORLD", Var::World),
    ("INSTANCE", Var::Instance),
    ("SERVICE", Var::Service),
    ("ONLINE", Var::Online),
    ("MAX_PLAYERS", Var::MaxPlayers),
    ("NETWORK_ONLINE", Var::NetworkOnline),
    ("PING", Var::Ping),
    ("TPS", Var::Tps),
];

#[derive(Clone, Debug, PartialEq)]
enum Piece {
    Words(String),
    Var(Var),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Format {
    source: String,
    /// Text of one style each.
    parts: Vec<(Text, Vec<Piece>)>,
}

/// What a format can say about a player.
pub(crate) struct Facts<'a> {
    pub g: &'a TenantInner,
    pub p: &'a ConnectedPlayer,
    home: &'a Home,
    place: Arc<Place>,
    /// Most texts do not ask for it.
    rank: OnceCell<RankInfo>,
    message: &'a str,
    tps: f64,
}

/// `{NAME}` at the start of a text, with its length.
fn place_at(s: &str) -> Option<(&str, usize)> {
    let end = s.strip_prefix('{')?.find('}')?;
    let name = &s[1..=end];
    let looks_like_one = !name.is_empty() && name.bytes().all(|b| b.is_ascii_uppercase() || b == b'_');
    looks_like_one.then_some((name, end + 2))
}

fn pieces(s: &str) -> Vec<Piece> {
    let (mut out, mut words, mut rest) = (Vec::new(), String::new(), s);
    while let Some(c) = rest.chars().next() {
        let var = place_at(rest).and_then(|(name, len)| Some((VARS.iter().find(|v| v.0 == name)?.1, len)));
        if let Some((var, len)) = var {
            if !words.is_empty() {
                out.push(Piece::Words(std::mem::take(&mut words)));
            }
            out.push(Piece::Var(var));
            rest = &rest[len..];
        } else {
            words.push(c);
            rest = &rest[c.len_utf8()..];
        }
    }
    if !words.is_empty() {
        out.push(Piece::Words(words));
    }
    out
}

impl Format {
    /// For lines in the chat.
    pub fn chat(source: &str) -> Result<Self, String> {
        if !source.contains("{MESSAGE}") {
            return Err("chat_format needs {MESSAGE} somewhere, or nobody sees what others write".into());
        }
        if source.contains('\n') {
            return Err("chat_format is one line".into());
        }
        Self::parse("chat_format", source, true)
    }

    /// For the space above and below the list of players.
    pub fn tab(setting: &str, source: &str) -> Result<Self, String> {
        // A line break after the opening quotes is already gone, and the last one is only there to close them nicely.
        let source = source.replace("\r\n", "\n");
        Self::parse(setting, source.strip_suffix('\n').unwrap_or(&source), false)
    }

    fn parse(setting: &str, source: &str, chat: bool) -> Result<Self, String> {
        for (i, _) in source.match_indices('{') {
            let Some((name, _)) = place_at(&source[i..]) else { continue };
            if !VARS.iter().any(|v| v.0 == name && (chat || v.1 != Var::Message)) {
                let all: Vec<String> = VARS.iter().filter(|v| chat || v.1 != Var::Message).map(|v| format!("{{{}}}", v.0)).collect();
                return Err(format!("{setting} cannot have {{{name}}}. There are {}", all.join(" ")));
            }
        }
        let text = styled(source);
        let flat = if text.extra.is_empty() { vec![text] } else { text.extra };
        let part = |t: Text| {
            let words = pieces(t.text.as_deref().unwrap_or_default());
            (Text { text: None, ..t }, words)
        };
        let parts = flat.into_iter().map(part).filter(|p| !p.1.is_empty()).collect();
        Ok(Self { source: source.into(), parts })
    }

    pub fn source(&self) -> &str {
        &self.source
    }

    pub fn is_empty(&self) -> bool {
        self.source.is_empty()
    }

    fn fill(&self, f: &Facts) -> Text {
        let mut out = Text::new("");
        for (style, pieces) in &self.parts {
            let mut part = Text { text: Some(String::new()), ..style.clone() };
            part.extra = pieces
                .iter()
                .filter_map(|piece| match piece {
                    Piece::Words(words) => Some(Text::new(words.clone())),
                    Piece::Var(var) => f.text(*var),
                })
                .collect();
            out.extra.push(part);
        }
        out
    }
}

impl<'a> Facts<'a> {
    fn new(home: &'a Home, g: &'a TenantInner, p: &'a ConnectedPlayer, message: &'a str) -> Self {
        let rate = f64::from(g.tick_rate.tickrate);
        let mspt = home.pace.mspt();
        let tps = if mspt > 50.0 { (1000.0 / mspt).min(rate) } else { rate };
        Self { g, p, home, place: home.place(), rank: OnceCell::new(), message, tps }
    }

    fn rank(&self) -> &RankInfo {
        self.rank.get_or_init(|| self.home.layout.permissions.shown_rank(self.p.uuid, Some(&self.place)))
    }

    /// Players of a Service, or of an Instance such as `survival/main`.
    pub fn online_at(&self, address: &str) -> usize {
        let (service, instance) = address.split_once('/').map_or((address, None), |(s, i)| (s, Some(i)));
        let now = self.home.layout.now();
        let all = now.services.get(service).into_iter().flat_map(|s| &s.instances);
        let rooms = all.filter(|(name, _)| instance.is_none_or(|i| i == *name)).filter_map(|(_, i)| self.home.layout.plugins.room(&i.storage_id));
        rooms.map(|r| r.players.lock().len()).sum()
    }

    pub fn text(&self, var: Var) -> Option<Text> {
        let g = self.g;
        let nothing = Text::default();
        Some(match var {
            Var::Prefix => Some(self.rank().prefix.clone()).filter(|t| *t != nothing)?,
            Var::Suffix => Some(self.rank().suffix.clone()).filter(|t| *t != nothing)?,
            Var::Name => Text::new(&self.p.username).on_click_suggest(format!("/tell {} ", self.p.username)),
            Var::Message => Text::new(self.message),
            Var::Rank => Text::new(&self.rank().name),
            Var::World => Text::new(self.p.dimension.world.name()),
            Var::Instance => Text::new(&self.place.instance),
            Var::Service => Text::new(&self.place.service),
            Var::Online => Text::new(g.players.len().to_string()),
            Var::MaxPlayers => Text::new(g.meta.max_players.to_string()),
            Var::NetworkOnline => Text::new(self.home.layout.plugins.online().to_string()),
            Var::Ping => Text::new(self.p.ping.ms.to_string()),
            Var::Tps => Text::new(format!("{:.1}", self.tps)),
        })
    }
}

impl TenantRuntime {
    pub(crate) fn facts<'a>(&'a self, g: &'a TenantInner, p: &'a ConnectedPlayer, message: &'a str) -> Option<Facts<'a>> {
        Some(Facts::new(self.home.as_ref()?, g, p, message))
    }

    fn filled(&self, g: &TenantInner, p: &ConnectedPlayer, format: &Format, message: &str) -> Option<Text> {
        Some(format.fill(&self.facts(g, p, message)?))
    }

    /// Whether everything that is said comes from the server, and nobody expects signatures. Without online mode there are
    /// none, and clients greet everybody with a warning about that. They do not if the server says that it takes care of
    /// signatures, but then they refuse messages of players. So this is only for where there are no such messages.
    pub(crate) fn chat_is_its_own(&self, g: &TenantInner) -> bool {
        let own = |home: &crate::tenant::Home| home.instance().chat_format.source() != VANILLA_CHAT;
        !g.settings.online_mode && self.home.as_deref().is_some_and(own)
    }

    /// A line of the chat in the format of the Instance. `None` when it is to look like in vanilla.
    pub(crate) fn chat_line(&self, g: &TenantInner, p: &ConnectedPlayer, message: &str) -> Option<atomic_protocol::text::Text> {
        let instance = self.home.as_ref()?.instance();
        if instance.chat_format.source() == VANILLA_CHAT {
            return None;
        }
        Some(crate::plugins::values::text(&self.filled(g, p, &instance.chat_format, message)?))
    }

    /// Tell everybody what stands around the list of players, if it is not what they know.
    pub(crate) fn sync_tab(&self, g: &mut TenantInner) {
        let Some(home) = &self.home else { return };
        let instance = home.instance();
        let (top, bottom) = (&instance.tab_top, &instance.tab_bottom);
        if top.is_empty() && bottom.is_empty() && g.players.values().all(|p| p.tab.is_none()) {
            return;
        }
        let ids: Vec<i32> = g.players.keys().copied().collect();
        for eid in ids {
            let p = &g.players[&eid];
            let (Some(a), Some(b)) = (self.filled(g, p, top, ""), self.filled(g, p, bottom, "")) else { return };
            let now = [a.to_json(), b.to_json()];
            if p.tab.as_deref() == Some(&now) {
                continue;
            }
            let packet = build_packet(play_cb::TAB_LIST, self.compression(), |w| {
                crate::plugins::values::text(&a).write_nbt(w);
                crate::plugins::values::text(&b).write_nbt(w);
            });
            let _ = p.tx.try_send(packet);
            if let Some(p) = g.players.get_mut(&eid) {
                p.tab = Some(Box::new(now));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn places_and_colors_are_found() {
        let f = Format::chat("&7[{WORLD}] &a{NAME}&r: {MESSAGE} {not one} {").unwrap();
        let shape: Vec<(Option<&str>, usize)> = f.parts.iter().map(|(s, p)| (s.color.as_deref(), p.len())).collect();
        assert_eq!(shape, [(Some("gray"), 3), (Some("green"), 1), (None, 3)]);
        assert_eq!(f.parts[2].1[2], Piece::Words(" {not one} {".into()));
        assert_eq!(f.source(), "&7[{WORLD}] &a{NAME}&r: {MESSAGE} {not one} {");
    }

    #[test]
    fn mistakes_are_named() {
        assert!(Format::chat("{NAME}").unwrap_err().contains("{MESSAGE}"));
        assert!(Format::chat("{NAEM}: {MESSAGE}").unwrap_err().contains("cannot have {NAEM}"));
        assert!(Format::chat("{NAME}:\n{MESSAGE}").unwrap_err().contains("one line"));
        let e = Format::tab("tab_format_top", "{MESSAGE}").unwrap_err();
        assert!(e.starts_with("tab_format_top cannot have {MESSAGE}") && e.contains("{ONLINE}"), "{e}");
    }

    #[test]
    fn a_tab_keeps_its_lines() {
        let f = Format::tab("tab_format_top", "&lHello\r\n\r\n{ONLINE} here\r\n").unwrap();
        assert_eq!(f.source(), "&lHello\n\n{ONLINE} here");
        assert!(Format::tab("tab_format_top", "").unwrap().is_empty());
    }
}

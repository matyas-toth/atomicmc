//! Boss bars and dialogs of plugins.

use super::serve::invalid;
use super::{gone, values};
use crate::tenant::{TenantInner, TenantRuntime};
use crate::vanilla::entity_nbt::item_nbt;
use crate::vanilla::nbt::{Compound, Tag, parse_snbt, read_payload};
use atomic_plugin_api::{BossBar, Call, Dialog, DialogBody, Error, ErrorCode, Question, Text};
use atomic_protocol::ids::play_cb;
use atomic_protocol::types::{PacketReader, build_packet};
use serde_json::Value;
use std::collections::BTreeMap;
use uuid::Uuid;

/// Bars a player can have at the same time.
const BARS: usize = 16;
/// Questions, buttons and pieces of text in a dialog.
const PIECES: usize = 100;
/// What a click in a dialog of a plugin is called.
const ANSWER: &str = "atomicmc:dialog";

/// A bar a client shows at the moment.
pub struct Bar {
    plugin: String,
    name: String,
    id: Uuid,
    shows: BossBar,
}

/// A dialog somebody has open.
pub struct Asked {
    plugin: usize,
    dialog: u64,
    questions: Vec<Question>,
    buttons: usize,
}

impl Asked {
    /// Plugins have other places in the list now.
    pub(super) fn follow(self, moves: &[Option<usize>]) -> Option<Self> {
        Some(Self { plugin: moves.get(self.plugin).copied().flatten()?, ..self })
    }
}

fn tag(text: &Text) -> Tag {
    parse_snbt(&text.to_json()).unwrap_or_else(|_| Tag::String(text.plain()))
}

fn table<const N: usize>(all: [(&str, Tag); N]) -> Compound {
    let mut c = Compound::new();
    for (name, value) in all {
        c.put(name, value);
    }
    c
}

fn word(s: &str) -> Tag {
    Tag::String(s.into())
}

fn width(w: u16) -> Tag {
    Tag::Int(i32::from(w.clamp(1, 1024)))
}

/// `Dialog.DIRECT_CODEC`
fn describe(number: u64, d: &Dialog) -> Result<Compound, Error> {
    if d.buttons.is_empty() {
        return Err(invalid("A dialog needs a button"));
    }
    if d.buttons.len() > PIECES || d.questions.len() > PIECES || d.body.len() > PIECES {
        return Err(invalid(format!("A dialog has at most {PIECES} of each")));
    }
    let mut body = Vec::new();
    for b in &d.body {
        body.push(Tag::Compound(match b {
            DialogBody::Text { text, width: w } => {
                table([("type", word("minecraft:plain_message")), ("contents", tag(text)), ("width", width(*w))])
            }
            DialogBody::Item { item, text } => {
                let stack = values::stack(item)?;
                let mut c = table([("type", word("minecraft:item")), ("item", Tag::Compound(item_nbt(&stack)))]);
                if let Some(text) = text {
                    c.put("description", tag(text));
                }
                c
            }
        }));
    }
    let mut inputs = Vec::new();
    for q in &d.questions {
        let (name, mut c) = match q {
            Question::Text { name, label, initial, max_length, lines } => {
                let most = (*max_length).clamp(1, 32_000);
                let initial: String = initial.chars().take(usize::from(most)).collect();
                let mut c = table([
                    ("type", word("minecraft:text")),
                    ("label", tag(label)),
                    ("initial", Tag::String(initial)),
                    ("max_length", Tag::Int(i32::from(most))),
                    ("width", width(260)),
                ]);
                if *lines > 1 {
                    let lines = i32::from((*lines).min(50));
                    c.put(
                        "multiline",
                        Tag::Compound(table([
                            ("max_lines", Tag::Int(lines)),
                            ("height", Tag::Int((lines * 9 + 10).min(512))),
                        ])),
                    );
                }
                (name, c)
            }
            Question::Toggle { name, label, initial } => (
                name,
                table([
                    ("type", word("minecraft:boolean")),
                    ("label", tag(label)),
                    ("initial", Tag::Byte(i8::from(*initial))),
                ]),
            ),
            Question::Choice { name, label, options, initial } => {
                if options.is_empty() || *initial >= options.len() {
                    return Err(invalid(format!(
                        "The question {name} needs options, and the first one to be among them"
                    )));
                }
                let one = |(i, (id, text)): (usize, &(String, Text))| {
                    Tag::Compound(table([
                        ("id", word(id)),
                        ("display", tag(text)),
                        ("initial", Tag::Byte(i8::from(i == *initial))),
                    ]))
                };
                let options = options.iter().enumerate().map(one).collect();
                (
                    name,
                    table([
                        ("type", word("minecraft:single_option")),
                        ("label", tag(label)),
                        ("options", Tag::List(options)),
                        ("width", width(260)),
                    ]),
                )
            }
            Question::Slider { name, label, from, to, step, initial } => {
                if ![from, to, step, initial].iter().all(|v| v.is_finite()) || *step <= 0.0 || from == to {
                    return Err(invalid(format!("The slider {name} needs two ends and a step above 0")));
                }
                let initial = initial.clamp(from.min(*to), from.max(*to));
                (
                    name,
                    table([
                        ("type", word("minecraft:number_range")),
                        ("label", tag(label)),
                        ("start", Tag::Float(*from)),
                        ("end", Tag::Float(*to)),
                        ("step", Tag::Float(*step)),
                        ("initial", Tag::Float(initial)),
                        ("width", width(260)),
                    ]),
                )
            }
        };
        // Names go through a template of the game that takes nothing else.
        if name.is_empty() || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
            return Err(invalid(format!("{name:?} cannot be the name of a question. Use letters, digits and _")));
        }
        c.put("key", word(name));
        inputs.push(Tag::Compound(c));
    }
    let button = |(i, b): (usize, &atomic_plugin_api::DialogButton)| {
        let add = table([("atomic_dialog", Tag::Long(number as i64)), ("atomic_button", Tag::Int(i as i32))]);
        let action = table([
            ("type", word("minecraft:dynamic/custom")),
            ("id", word(ANSWER)),
            ("additions", Tag::Compound(add)),
        ]);
        let mut c = table([("label", tag(&b.label)), ("width", width(b.width)), ("action", Tag::Compound(action))]);
        if let Some(hint) = &b.hint {
            c.put("tooltip", tag(hint));
        }
        Tag::Compound(c)
    };
    let mut out = table([
        ("type", word("minecraft:multi_action")),
        ("title", tag(&d.title)),
        ("body", Tag::List(body)),
        ("inputs", Tag::List(inputs)),
        ("can_close_with_escape", Tag::Byte(i8::from(d.can_close))),
        ("pause", Tag::Byte(0)),
        ("after_action", word("close")),
        ("actions", Tag::List(d.buttons.iter().enumerate().map(button).collect())),
    ]);
    out.put("columns", Tag::Int(i32::from(d.columns.clamp(1, 10))));
    Ok(out)
}

/// What the client filled in for a question. `None` if its window could not have said that, which only a changed client
/// does. What it says nothing about is as it was at first.
fn answer(q: &Question, said: Option<&Tag>) -> Option<(String, Value)> {
    Some(match (q, said) {
        (Question::Text { name, initial, max_length, .. }, None) => {
            (name.clone(), initial.chars().take(usize::from((*max_length).max(1))).collect::<String>().into())
        }
        (Question::Text { name, max_length, .. }, Some(Tag::String(s))) => {
            // Clients count as Java does.
            (s.encode_utf16().count() <= usize::from((*max_length).clamp(1, 32_000))).then(|| (name.clone(), s.as_str().into()))?
        }
        (Question::Toggle { name, initial, .. }, None) => (name.clone(), (*initial).into()),
        (Question::Toggle { name, .. }, Some(Tag::Byte(b @ 0..=1))) => (name.clone(), (*b == 1).into()),
        (Question::Choice { name, options, initial, .. }, None) => (name.clone(), options.get(*initial)?.0.as_str().into()),
        (Question::Choice { name, options, .. }, Some(Tag::String(s))) => {
            options.iter().any(|o| o.0 == *s).then(|| (name.clone(), s.as_str().into()))?
        }
        (Question::Slider { name, from, to, initial, .. }, said) => {
            let (low, high) = (f64::from(from.min(*to)), f64::from(from.max(*to)));
            let n = match said {
                Some(Tag::String(_)) => return None,
                Some(n) => n.as_f64()?,
                None => f64::from(*initial).clamp(low, high),
            };
            // Clients calculate it in steps, which may be a hair beside the end.
            let hair = (high - low) * 1.0e-4;
            (n >= low - hair && n <= high + hair).then(|| (name.clone(), n.clamp(low, high).into()))?
        }
        _ => return None,
    })
}

impl TenantRuntime {
    pub(super) fn show_bar_of(
        &self,
        g: &mut TenantInner,
        plugin: &str,
        eid: i32,
        name: String,
        bar: Option<BossBar>,
    ) -> Result<(), Error> {
        let comp = self.compression;
        if let Some(b) = &bar {
            if !b.progress.is_finite() || ![0, 6, 10, 12, 20].contains(&b.notches) {
                return Err(invalid(
                    "The progress of a bar is a number from 0 to 1, and it has 0, 6, 10, 12 or 20 notches",
                ));
            }
        }
        let Some(p) = g.players.get_mut(&eid) else { return Ok(()) };
        let tx = p.tx.clone();
        let change = |id: Uuid, what: i32, f: &dyn Fn(&mut atomic_protocol::types::PacketWriter)| {
            let _ = tx.try_send(build_packet(play_cb::BOSS_EVENT, comp, |w| {
                w.write_uuid(id);
                w.write_varint(what);
                f(w);
            }));
        };
        let notches = |b: &BossBar| [0, 6, 10, 12, 20].iter().position(|n| *n == b.notches).unwrap_or(0) as i32;
        let at = p.plugin_bars.iter().position(|b| b.plugin == plugin && b.name == name);
        match (at, bar) {
            (Some(at), None) => change(p.plugin_bars.remove(at).id, 1, &|_| {}),
            (None, None) => {}
            (None, Some(new)) => {
                if p.plugin_bars.len() >= BARS {
                    return Err(Error::new(ErrorCode::Busy, format!("A player has up to {BARS} bars")));
                }
                let id = Uuid::new_v4();
                change(id, 0, &|w| {
                    values::text(&new.title).write_nbt(w);
                    w.write_f32(new.progress.clamp(0.0, 1.0));
                    w.write_varint(new.color as i32);
                    w.write_varint(notches(&new));
                    w.write_u8(0);
                });
                p.plugin_bars.push(Bar { plugin: plugin.into(), name, id, shows: new });
            }
            (Some(at), Some(new)) => {
                let old = &mut p.plugin_bars[at];
                if old.shows.progress != new.progress {
                    change(old.id, 2, &|w| w.write_f32(new.progress.clamp(0.0, 1.0)));
                }
                if old.shows.title != new.title {
                    change(old.id, 3, &|w| values::text(&new.title).write_nbt(w));
                }
                if (old.shows.color, old.shows.notches) != (new.color, new.notches) {
                    change(old.id, 4, &|w| {
                        w.write_varint(new.color as i32);
                        w.write_varint(notches(&new));
                    });
                }
                old.shows = new;
            }
        }
        Ok(())
    }

    /// Bars and dialogs of a plugin that stops.
    pub(super) fn clear_screens_of(&self, g: &mut TenantInner, index: usize, plugin: &str) {
        let ids: Vec<i32> = g.players.keys().copied().collect();
        for eid in ids {
            let Some(p) = g.players.get_mut(&eid) else { continue };
            let names: Vec<String> =
                p.plugin_bars.iter().filter(|b| b.plugin == plugin).map(|b| b.name.clone()).collect();
            if p.asked.as_ref().is_some_and(|a| a.plugin == index) {
                self.close_dialog_of(g, eid);
            }
            for name in names {
                let _ = self.show_bar_of(g, plugin, eid, name, None);
            }
        }
    }

    pub(super) fn open_dialog(
        &self,
        g: &mut TenantInner,
        plugin: usize,
        eid: i32,
        dialog: &Dialog,
    ) -> Result<u64, Error> {
        let number = g.plugins.as_mut().ok_or_else(|| gone("No plugins"))?.number();
        let all = describe(number, dialog)?;
        // A screen of the server would still be there below it.
        self.close_menu(g, eid, true, false);
        let Some(p) = g.players.get_mut(&eid) else { return Err(gone("The player is not in this Instance")) };
        let asked = Asked { plugin, dialog: number, questions: dialog.questions.clone(), buttons: dialog.buttons.len() };
        let before = p.asked.replace(asked);
        let _ = p.tx.try_send(build_packet(play_cb::SHOW_DIALOG, self.compression, |w| {
            w.write_varint(0);
            let mut b = vec![10];
            Tag::Compound(all.clone()).write_payload(&mut b);
            w.write_bytes(&b);
        }));
        if let Some(before) = before {
            self.dialog_gone(g, before);
        }
        Ok(number)
    }

    /// Nobody can answer it any more. The plugin hears of it in the next tick, because it may be the one that did it.
    pub(crate) fn dialog_gone(&self, g: &mut TenantInner, asked: Asked) {
        self.tell_later(g, asked.plugin, Call::DialogGone { dialog: asked.dialog });
    }

    pub(super) fn close_dialog_of(&self, g: &mut TenantInner, eid: i32) {
        let Some(p) = g.players.get_mut(&eid) else { return };
        let Some(asked) = p.asked.take() else { return };
        let _ = p.tx.try_send(build_packet(play_cb::CLEAR_DIALOG, self.compression, |_| {}));
        self.dialog_gone(g, asked);
    }

    /// `ServerboundCustomClickActionPacket`. Only answers to what the player was asked last count.
    pub(crate) fn handle_custom_click(&self, eid: i32, payload: &[u8]) {
        let mut r = PacketReader::new(payload);
        let read = || -> Option<Compound> {
            if r.read_str(32_767).ok()? != ANSWER || !(1..=65_536).contains(&r.read_varint().ok()?) {
                return None;
            }
            match read_payload(r.read_u8().ok()?, &mut r)? {
                Tag::Compound(c) => Some(c),
                _ => None,
            }
        };
        let Some(mut all) = { read }() else { return };
        let number = |t: Option<Tag>| t.and_then(|t| t.as_f64()).unwrap_or(-1.0);
        let (dialog, button) = (number(all.remove("atomic_dialog")), number(all.remove("atomic_button")));
        let g = &mut *self.inner.lock();
        let Some(player) = Self::plugin_player(g, eid) else { return };
        let asked = g.players.get_mut(&eid).and_then(|p| p.asked.take_if(|a| a.dialog as f64 == dialog));
        let Some(asked) = asked else { return };
        let values: Option<BTreeMap<String, Value>> = asked.questions.iter().map(|q| answer(q, all.get(q.name()))).collect();
        let pressed = (0..asked.buttons).find(|b| *b as f64 == button);
        let (Some(values), Some(button)) = (values, pressed) else { return self.dialog_gone(g, asked) };
        let call = Call::DialogAnswer { dialog: asked.dialog, player, button: button as u32, values };
        self.tell_plugin(g, asked.plugin, &call);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dialogs_have_the_form_of_the_game() {
        crate::vanilla::components::install();
        let button = atomic_plugin_api::DialogButton { label: "OK".into(), hint: None, width: 100 };
        let mut d = Dialog {
            title: "Hi".into(),
            body: vec![
                DialogBody::Text { text: "a".into(), width: 200 },
                DialogBody::Item { item: atomic_plugin_api::Item::new("diamond"), text: None },
            ],
            questions: vec![Question::Slider {
                name: "n".into(),
                label: "N".into(),
                from: 0.0,
                to: 5.0,
                step: 1.0,
                initial: 9.0,
            }],
            buttons: vec![button],
            columns: 2,
            can_close: true,
        };
        let text = crate::vanilla::nbt::to_snbt(&Tag::Compound(describe(7, &d).unwrap()));
        for part in [
            "minecraft:multi_action",
            "minecraft:diamond",
            "initial: 5.0f",
            "atomic_dialog: 7L",
            "minecraft:dynamic/custom",
        ] {
            assert!(text.contains(part), "{part} is missing: {text}");
        }
        d.questions.push(Question::Toggle { name: "not this".into(), label: "x".into(), initial: true });
        assert!(describe(7, &d).unwrap_err().message.contains("not this"));
        d.buttons.clear();
        assert!(describe(7, &d).is_err());
    }

    #[test]
    fn answers_have_to_fit_their_questions() {
        let (name, label) = (|| "q".to_string(), || Text::from("Q"));
        let text = Question::Text { name: name(), label: label(), initial: "Nemo".into(), max_length: 5, lines: 1 };
        let toggle = Question::Toggle { name: name(), label: label(), initial: true };
        let options = vec![("red".to_string(), label()), ("blue".to_string(), label())];
        let choice = Question::Choice { name: name(), label: label(), options, initial: 1 };
        let slider = Question::Slider { name: name(), label: label(), from: 9.0, to: 1.0, step: 0.1, initial: 20.0 };
        let says = |q: &Question, t: Option<Tag>| answer(q, t.as_ref()).map(|a| a.1);
        let s = |s: &str| Some(Tag::String(s.into()));

        assert_eq!(says(&text, s("Dory!")), Some("Dory!".into()));
        assert_eq!(says(&text, s("Marlin")), None, "longer than the field");
        assert_eq!(says(&text, s("🐟🐟🐟")), None, "each is two for a client");
        assert_eq!(says(&text, Some(Tag::Int(5))), None);
        assert_eq!(says(&toggle, Some(Tag::Byte(0))), Some(false.into()));
        assert_eq!((says(&toggle, Some(Tag::Byte(7))), says(&toggle, s("true"))), (None, None));
        assert_eq!((says(&choice, s("red")), says(&choice, s("gold"))), (Some("red".into()), None));
        assert_eq!(says(&slider, Some(Tag::Float(2.5))), Some(2.5.into()));
        assert_eq!(says(&slider, Some(Tag::Float(9.0001))), Some(9.0.into()));
        for n in [0.5, 9.5, f32::NAN, f32::INFINITY] {
            assert_eq!(says(&slider, Some(Tag::Float(n))), None, "{n}");
        }
        assert_eq!(says(&slider, s("2.5")), None);
        // What is not there is as it was.
        let first = [&text, &toggle, &choice, &slider].map(|q| says(q, None).unwrap());
        assert_eq!(first, [Value::from("Nemo"), true.into(), "blue".into(), 9.0.into()]);
    }
}

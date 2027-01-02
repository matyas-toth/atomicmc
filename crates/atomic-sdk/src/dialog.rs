use crate::rt::{ask, handlers};
use crate::{Item, Player, Result, Text};
use atomic_plugin_api::{self as api, DialogBody, DialogButton, Question, Request};
use serde_json::Value;
use std::collections::BTreeMap;
use std::rc::Rc;

pub(crate) type Pressed = Rc<dyn Fn(&Answer)>;

/// A window of the game with text, questions and buttons. It closes when a button is pressed. Since 1.12.
///
/// ```
/// # use atomic_sdk::prelude::*;
/// # fn f(player: &Player) -> Result<()> {
/// Dialog::new("Name your boat")
///     .text("Everybody will see it.")
///     .input("name", "Name", "", 20)
///     .button("Done", |a| a.player.tell(format!("She is called {} now", a.text("name"))))
///     .button("Never mind", |_| {})
///     .show(player)?;
/// # Ok(())
/// # }
/// ```
#[must_use = "a dialog only opens with `.show(player)`"]
pub struct Dialog {
    dialog: api::Dialog,
    pressed: Vec<Pressed>,
}

impl Dialog {
    pub fn new(title: impl Into<Text>) -> Self {
        let dialog = api::Dialog {
            title: title.into(),
            body: Vec::new(),
            questions: Vec::new(),
            buttons: Vec::new(),
            columns: 2,
            can_close: true,
        };
        Self { dialog, pressed: Vec::new() }
    }

    pub fn text(mut self, text: impl Into<Text>) -> Self {
        self.dialog.body.push(DialogBody::Text { text: text.into(), width: 260 });
        self
    }

    /// An item with its tooltip.
    pub fn item(mut self, item: Item) -> Self {
        self.dialog.body.push(DialogBody::Item { item, text: None });
        self
    }

    /// A line to type into, of up to `max_length` letters.
    pub fn input(mut self, name: &str, label: impl Into<Text>, initial: &str, max_length: u16) -> Self {
        self.dialog.questions.push(Question::Text {
            name: name.into(),
            label: label.into(),
            initial: initial.into(),
            max_length,
            lines: 1,
        });
        self
    }

    /// The same with room for several lines.
    pub fn input_lines(mut self, name: &str, label: impl Into<Text>, lines: u8, max_length: u16) -> Self {
        self.dialog.questions.push(Question::Text {
            name: name.into(),
            label: label.into(),
            initial: String::new(),
            max_length,
            lines,
        });
        self
    }

    pub fn toggle(mut self, name: &str, label: impl Into<Text>, initial: bool) -> Self {
        self.dialog.questions.push(Question::Toggle { name: name.into(), label: label.into(), initial });
        self
    }

    /// One of several: what the answer is, and what stands there.
    pub fn choice<T: Into<Text>>(
        mut self,
        name: &str,
        label: impl Into<Text>,
        options: impl IntoIterator<Item = (String, T)>,
        initial: usize,
    ) -> Self {
        let options = options.into_iter().map(|(id, text)| (id, text.into())).collect();
        self.dialog.questions.push(Question::Choice { name: name.into(), label: label.into(), options, initial });
        self
    }

    /// A number from `from` to `to`.
    pub fn slider(mut self, name: &str, label: impl Into<Text>, from: f32, to: f32, step: f32, initial: f32) -> Self {
        self.dialog.questions.push(Question::Slider {
            name: name.into(),
            label: label.into(),
            from,
            to,
            step,
            initial,
        });
        self
    }

    pub fn button(self, label: impl Into<Text>, pressed: impl Fn(&Answer) + 'static) -> Self {
        self.button_with(label, None, pressed)
    }

    /// A button with words under the mouse.
    pub fn button_with(
        mut self,
        label: impl Into<Text>,
        hint: Option<Text>,
        pressed: impl Fn(&Answer) + 'static,
    ) -> Self {
        self.dialog.buttons.push(DialogButton { label: label.into(), hint, width: 150 });
        self.pressed.push(Rc::new(pressed));
        self
    }

    /// Buttons next to each other. Two unless it is set.
    pub fn columns(mut self, columns: u8) -> Self {
        self.dialog.columns = columns;
        self
    }

    /// Keep Escape from closing it, so that somebody has to press a button.
    pub fn must_answer(mut self) -> Self {
        self.dialog.can_close = false;
        self
    }

    /// Open it. What the player had open before is closed.
    pub fn show(self, player: &Player) -> Result<()> {
        let id = ask(&Request::OpenDialog { player: player.id, dialog: Box::new(self.dialog) })?;
        handlers(|h| h.dialogs.insert(player.id, (id, self.pressed)));
        Ok(())
    }
}

/// What somebody filled in when they pressed a button. Since 1.12.
#[derive(Clone, Debug)]
pub struct Answer {
    pub player: Player,
    pub(crate) values: BTreeMap<String, Value>,
}

impl Answer {
    /// What was typed or chosen. Empty if there is no such question.
    pub fn text(&self, name: &str) -> &str {
        self.values.get(name).and_then(Value::as_str).unwrap_or_default()
    }

    pub fn number(&self, name: &str) -> f64 {
        self.values.get(name).and_then(Value::as_f64).unwrap_or_default()
    }

    pub fn is_on(&self, name: &str) -> bool {
        self.values.get(name).and_then(Value::as_bool).unwrap_or_default()
    }
}

//! The look of what AtomicMC itself says, by the rules in `docs/dev/messages.md`: `region › define › mine is protected now`.

use atomic_sdk::prelude::*;

const CRUMB: &str = "#B98AFF";
const QUIET: &str = "#AFA0C8";
const TEXT: &str = "#E9DEFB";
const NAME: &str = "#FF9F5A";
/// Values in a row, and commands.
const VALUE: &str = "#FFCFA3";
const WARNING: &str = "#FFC94D";
const ERROR: &str = "#FF6B81";

fn crumb(command: &str) -> Text {
    command
        .split(' ')
        .fold(Text::new(""), |all, word| all.append(Text::new(word).color(CRUMB)).append(Text::new(" › ").color(QUIET)))
}

/// Commands between backticks go into the chat line with a click.
fn sentence(text: &str, color: &str) -> Text {
    text.split('`').enumerate().filter(|(_, part)| !part.is_empty()).fold(Text::new(""), |all, (i, part)| {
        all.append(match i % 2 {
            0 => Text::new(part).color(color),
            _ => Text::new(part).color(VALUE).on_click_suggest(part),
        })
    })
}

/// An answer. The name stands where the text has `{}`.
pub fn said(command: &str, text: &str, name: &str) -> Text {
    let (before, after) = text.split_once("{}").unwrap_or((text, ""));
    let named = crumb(command).append(sentence(before, TEXT));
    if text == before { named } else { named.append(Text::new(name).color(NAME)).append(sentence(after, TEXT)) }
}

pub fn warned(command: &str, text: &str) -> Text {
    crumb(command).append(sentence(text, WARNING))
}

fn wrong(command: &str, text: &str) -> Text {
    crumb(command).append(sentence(text, ERROR))
}

/// A row below the first line of an answer. A click puts `line` into the chat line.
pub fn row(name: &str, detail: &str, line: Option<&str>) -> Text {
    let row = Text::new("  ").append(Text::new(format!("{name}: ")).color(NAME)).append(Text::new(detail).color(VALUE));
    match line {
        Some(line) => row.on_hover(line).on_click_suggest(line),
        None => row,
    }
}

/// What a region says to those who come or go.
pub fn plain(text: &str) -> Text {
    Text::new(text).color(TEXT)
}

pub fn count(n: usize, one: &str) -> String {
    if n == 1 { format!("1 {one}") } else { format!("{n} {one}s") }
}

/// Shows what went wrong with the command in front, which the server would not do for a plugin.
pub trait Told {
    fn told(self, cx: &CommandContext, command: &str);
}

impl Told for Result<()> {
    fn told(self, cx: &CommandContext, command: &str) {
        if let Err(why) = self {
            cx.reply(wrong(command, &why.message));
        }
    }
}

//! The look of what AtomicMC itself says, by the rules in `docs/dev/messages.md`: `home › You are at your home farm now`.

use atomic_sdk::prelude::*;

const CRUMB: &str = "#B98AFF";
const QUIET: &str = "#AFA0C8";
const TEXT: &str = "#E9DEFB";
const NAME: &str = "#FF9F5A";
/// Values in a row, and commands.
const VALUE: &str = "#FFCFA3";
const ERROR: &str = "#FF6B81";

fn crumb(command: &str) -> Text {
    Text::new("").append(Text::new(command).color(CRUMB)).append(Text::new(" › ").color(QUIET))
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

pub fn wrong(command: &str, text: &str) -> Text {
    crumb(command).append(sentence(text, ERROR))
}

/// A button behind a sentence.
pub fn button(label: &str, line: &str) -> Text {
    Text::new(label).color(VALUE).on_hover(line).on_click_run(line)
}

/// How many there are, and a row for each. A click on a row goes there.
pub fn list(player: &Player, command: &str, one: &str, rows: &[(String, String)]) {
    let many = if rows.len() == 1 { "" } else { "s" };
    player.tell(said(command, &format!("{} {one}{many}", rows.len()), ""));
    for (name, detail) in rows {
        let line = format!("/{command} {name}");
        let row = Text::new("  ")
            .append(Text::new(format!("{name}: ")).color(NAME))
            .append(Text::new(detail.as_str()).color(VALUE));
        player.tell(row.on_hover(line.as_str()).on_click_run(line.as_str()));
    }
}

/// Above the hotbar, where no command stands in front.
pub fn above_hotbar(before: &str, name: &str, after: &str) -> Text {
    Text::new("")
        .append(Text::new(before).color(TEXT))
        .append(Text::new(name).color(NAME))
        .append(Text::new(after).color(TEXT))
}

/// Shows what went wrong with the command in front, which the server would not do for a plugin.
pub trait Told {
    fn told(self, player: &Player, command: &str);
}

impl Told for Result<()> {
    fn told(self, player: &Player, command: &str) {
        if let Err(why) = self {
            player.tell(wrong(command, &why.message));
        }
    }
}

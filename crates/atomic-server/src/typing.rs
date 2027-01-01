//! What somebody types into the console, while it is typed.
//!
//! A terminal usually keeps a line to itself until Enter, so a log line that arrives would end up in the middle of it.
//! Here the server gets every key instead and shows the line itself. So the log can take it away and show it again below.

use std::collections::VecDeque;
use unicode_width::UnicodeWidthChar;

const HISTORY: usize = 500;
pub const PROMPT: &str = "> ";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Line {
    text: Vec<char>,
    cursor: usize,
}

impl Line {
    /// The prompt and as much of the line as fits, with the cursor in its place. It never takes a second row, because
    /// then it could not be taken away again.
    pub fn show(&self, columns: usize) -> String {
        let wide = |c: &char| c.width().unwrap_or(0);
        // One column stays free for the cursor.
        let mut room = columns.saturating_sub(PROMPT.len() + 1);
        let mut take = |c: &&char| {
            let fits = wide(c) <= room;
            room -= if fits { wide(c) } else { room };
            fits
        };
        let (before, after) = self.text.split_at(self.cursor);
        let from = self.cursor - before.iter().rev().take_while(&mut take).count();
        let after: Vec<&char> = after.iter().take_while(take).collect();
        let back: usize = after.iter().map(|c| wide(c)).sum();
        let mut shown = String::from(PROMPT);
        shown.extend(&before[from..]);
        shown.extend(after);
        if back != 0 {
            shown += &format!("\u{1b}[{back}D");
        }
        shown
    }

    fn insert(&mut self, c: char) {
        self.text.insert(self.cursor, c);
        self.cursor += 1;
    }

    fn word_left(&self) -> usize {
        let before = &self.text[..self.cursor];
        let word = before.iter().rposition(|c| *c != ' ').map_or(0, |at| at + 1);
        before[..word].iter().rposition(|c| *c == ' ').map_or(0, |at| at + 1)
    }

    fn word_right(&self) -> usize {
        let end = self.text.len();
        let word = (self.cursor..end).find(|&at| self.text[at] != ' ').unwrap_or(end);
        (word..end).find(|&at| self.text[at] == ' ').unwrap_or(end)
    }
}

impl From<&str> for Line {
    fn from(text: &str) -> Self {
        let text: Vec<char> = text.chars().collect();
        Self { cursor: text.len(), text }
    }
}

/// Turns what comes from the terminal into lines.
#[derive(Default)]
pub struct Editor {
    pub line: Line,
    /// The beginning of a key or character whose other bytes have not come yet.
    begun: Vec<u8>,
    history: VecDeque<String>,
    /// How many lines back in the history, and what was typed before going there.
    back: usize,
    draft: Line,
}

impl Editor {
    /// Returns the line if this byte ends it.
    pub fn byte(&mut self, byte: u8) -> Option<String> {
        match self.begun[..] {
            [0x1b] if matches!(byte, b'[' | b'O') => self.begun.push(byte),
            [0x1b, kind, ..] => {
                if kind == b'[' && !(0x40..=0x7e).contains(&byte) {
                    // No key has so many bytes.
                    if self.begun.len() < 32 {
                        self.begun.push(byte);
                    }
                    return None;
                }
                let begun = std::mem::take(&mut self.begun);
                self.special(&begun[2..], byte);
            }
            [first, ..] if first >= 0xc0 && byte & 0xc0 == 0x80 => {
                self.begun.push(byte);
                if self.begun.len() == first.leading_ones() as usize {
                    let begun = std::mem::take(&mut self.begun);
                    std::str::from_utf8(&begun).into_iter().flat_map(str::chars).for_each(|c| self.character(c));
                }
            }
            _ => {
                self.begun.clear();
                return self.plain(byte);
            }
        }
        None
    }

    fn character(&mut self, c: char) {
        if !c.is_control() {
            self.line.insert(c);
        }
    }

    fn plain(&mut self, byte: u8) -> Option<String> {
        let line = &mut self.line;
        let control = |c: u8| c & 0x1f;
        match byte {
            b'\r' | b'\n' => return Some(self.enter()),
            0x1b | 0xc0..=0xf7 => self.begun.push(byte),
            0x7f | 0x08 if line.cursor != 0 => {
                line.cursor -= 1;
                line.text.remove(line.cursor);
            }
            b' '..=b'~' => line.insert(byte.into()),
            _ if byte == control(b'a') => line.cursor = 0,
            _ if byte == control(b'e') => line.cursor = line.text.len(),
            _ if byte == control(b'u') => drop(line.text.drain(..std::mem::take(&mut line.cursor))),
            _ if byte == control(b'k') => line.text.truncate(line.cursor),
            _ if byte == control(b'w') => {
                let from = line.word_left();
                line.text.drain(from..line.cursor);
                line.cursor = from;
            }
            _ => {}
        }
        None
    }

    /// A key such as an arrow, which is `ESC [`, numbers, and a last byte.
    fn special(&mut self, numbers: &[u8], last: u8) {
        let line = &mut self.line;
        let by_word = numbers.ends_with(b";5") || numbers.ends_with(b";3");
        match (last, numbers) {
            (b'A', _) => self.history(self.back + 1),
            (b'B', _) if self.back != 0 => self.history(self.back - 1),
            (b'C', _) if by_word => line.cursor = line.word_right(),
            (b'D', _) if by_word => line.cursor = line.word_left(),
            (b'C', _) => line.cursor = line.text.len().min(line.cursor + 1),
            (b'D', _) => line.cursor = line.cursor.saturating_sub(1),
            (b'H', _) | (b'~', b"1" | b"7") => line.cursor = 0,
            (b'F', _) | (b'~', b"4" | b"8") => line.cursor = line.text.len(),
            (b'~', b"3") if line.cursor < line.text.len() => drop(line.text.remove(line.cursor)),
            _ => {}
        }
    }

    fn history(&mut self, back: usize) {
        if back > self.history.len() {
            return;
        }
        if self.back == 0 {
            self.draft = self.line.clone();
        }
        self.back = back;
        self.line = match back {
            0 => std::mem::take(&mut self.draft),
            _ => self.history[self.history.len() - back].as_str().into(),
        };
    }

    fn enter(&mut self) -> String {
        let line: String = std::mem::take(&mut self.line).text.into_iter().collect();
        self.back = 0;
        if !line.trim().is_empty() && self.history.back() != Some(&line) {
            self.history.push_back(line.clone());
            if self.history.len() > HISTORY {
                self.history.pop_front();
            }
        }
        line
    }
}

/// Lets the server have every key at once. Ctrl+C and the like do what they always do. Says whether that is possible:
/// stdin and stdout have to be a terminal that can take a line away again.
pub fn begin() -> bool {
    use std::io::IsTerminal;
    std::io::stdin().is_terminal() && std::io::stdout().is_terminal() && terminal::begin()
}

pub use terminal::{columns, restore};

#[cfg(unix)]
mod terminal {
    use std::sync::OnceLock;

    /// How the terminal was before.
    static BEFORE: OnceLock<libc::termios> = OnceLock::new();

    fn set(to: &libc::termios) -> bool {
        // SAFETY: The calls only read `to`. Whoever is not in the foreground would be stopped for changing the terminal.
        unsafe {
            libc::tcgetpgrp(libc::STDIN_FILENO) == libc::getpgrp()
                && libc::tcsetattr(libc::STDIN_FILENO, libc::TCSANOW, to) == 0
        }
    }

    pub fn begin() -> bool {
        if std::env::var_os("TERM").is_none_or(|term| term == "dumb") {
            return false;
        }
        // SAFETY: Zeros are a valid `termios`, which the call then fills.
        let (mut to, got) = unsafe {
            let mut now: libc::termios = std::mem::zeroed();
            let got = libc::tcgetattr(libc::STDIN_FILENO, &mut now) == 0;
            (now, got)
        };
        if !got {
            return false;
        }
        let before = to;
        to.c_lflag &= !(libc::ICANON | libc::ECHO);
        to.c_cc[libc::VMIN] = 1;
        to.c_cc[libc::VTIME] = 0;
        set(&to) && BEFORE.set(before).is_ok()
    }

    /// The terminal as it was before, for whoever uses it after the server.
    pub fn restore() {
        if let Some(before) = BEFORE.get() {
            set(before);
        }
    }

    pub fn columns() -> usize {
        // SAFETY: Zeros are a valid `winsize`, and the call only writes that.
        let columns = unsafe {
            let mut size: libc::winsize = std::mem::zeroed();
            libc::ioctl(libc::STDOUT_FILENO, libc::TIOCGWINSZ, &mut size);
            size.ws_col
        };
        if columns == 0 { 80 } else { columns.into() }
    }
}

#[cfg(windows)]
mod terminal {
    use std::sync::OnceLock;
    use windows_sys::Win32::System::Console::*;

    /// How input and output were before.
    static BEFORE: OnceLock<(CONSOLE_MODE, CONSOLE_MODE)> = OnceLock::new();

    fn set(which: STD_HANDLE, mode: CONSOLE_MODE) -> bool {
        // SAFETY: Neither call touches memory of ours.
        unsafe { SetConsoleMode(GetStdHandle(which), mode) != 0 }
    }

    pub fn begin() -> bool {
        let (mut input, mut output) = (0, 0);
        // SAFETY: The calls only write these two numbers.
        let got = unsafe {
            GetConsoleMode(GetStdHandle(STD_INPUT_HANDLE), &mut input) != 0
                && GetConsoleMode(GetStdHandle(STD_OUTPUT_HANDLE), &mut output) != 0
        };
        if !got || !set(STD_OUTPUT_HANDLE, output | ENABLE_PROCESSED_OUTPUT | ENABLE_VIRTUAL_TERMINAL_PROCESSING) {
            return false;
        }
        // The arrows then come as the same bytes as on Linux.
        let keys =
            input & !(ENABLE_LINE_INPUT | ENABLE_ECHO_INPUT) | ENABLE_PROCESSED_INPUT | ENABLE_VIRTUAL_TERMINAL_INPUT;
        if !set(STD_INPUT_HANDLE, keys) {
            set(STD_OUTPUT_HANDLE, output);
            return false;
        }
        BEFORE.set((input, output)).is_ok()
    }

    /// The terminal as it was before, for whoever uses it after the server.
    pub fn restore() {
        if let Some((input, output)) = BEFORE.get() {
            set(STD_INPUT_HANDLE, *input);
            set(STD_OUTPUT_HANDLE, *output);
        }
    }

    pub fn columns() -> usize {
        // SAFETY: Zeros are a valid value, and the call only writes that.
        let size = unsafe {
            let mut info: CONSOLE_SCREEN_BUFFER_INFO = std::mem::zeroed();
            GetConsoleScreenBufferInfo(GetStdHandle(STD_OUTPUT_HANDLE), &mut info);
            info.dwSize.X
        };
        if size <= 0 { 80 } else { size as usize }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn typed(editor: &mut Editor, text: &str) -> Vec<String> {
        text.bytes().filter_map(|byte| editor.byte(byte)).collect()
    }

    #[test]
    fn keys_change_the_line() {
        let after = |keys: &str| {
            let mut editor = Editor::default();
            typed(&mut editor, keys);
            (editor.line.text.iter().collect::<String>(), editor.line.cursor)
        };
        assert_eq!(after("lisx\u{7f}t"), ("list".into(), 4));
        assert_eq!(after("ist\u{1b}[Hl"), ("list".into(), 1));
        assert_eq!(after("lit\u{1b}[Ds"), ("list".into(), 3));
        assert_eq!(after("lxist\u{1b}[1~\u{1b}[C\u{1b}[3~"), ("list".into(), 1));
        assert_eq!(after("say hello you\u{1b}[1;5D\u{17}"), ("say you".into(), 4));
        assert_eq!(after("say you\u{1}\u{1b}[1;5C\u{b}"), ("say".into(), 3));
        assert_eq!(after("something\u{15}list"), ("list".into(), 4));
        assert_eq!(after("őű 🦀"), ("őű 🦀".into(), 4));
        // Nothing to go to or to delete, unknown keys, and Escape alone.
        assert_eq!(after("\u{7f}\u{1b}[D\u{1b}[3~\u{1b}[A\u{1b}[B\u{1b}[15~\u{1b}OP\u{4}\t\u{1b}a"), ("a".into(), 1));
    }

    #[test]
    fn enter_ends_lines_and_the_arrows_bring_them_back() {
        let mut editor = Editor::default();
        assert_eq!(typed(&mut editor, "list\nhelp\r\nhelp\n"), ["list", "help", "", "help"]);
        typed(&mut editor, "half\u{1b}[A\u{1b}[A\u{1b}[A");
        assert_eq!(editor.line, "list".into());
        typed(&mut editor, "\u{1b}[B\u{1b}[B");
        assert_eq!(editor.line, "half".into());
        assert_eq!(typed(&mut editor, "\u{1b}[A\n"), ["help"]);
        assert_eq!(editor.line, Line::default());
    }

    #[test]
    fn a_line_stays_in_one_row() {
        assert_eq!(Line::from("list").show(80), "> list");
        assert_eq!(Line { cursor: 1, ..Line::from("list") }.show(80), "> list\u{1b}[3D");
        assert_eq!(Line::from("0123456789").show(8), "> 56789");
        assert_eq!(Line { cursor: 0, ..Line::from("0123456789") }.show(8), "> 01234\u{1b}[5D");
        assert_eq!(Line::from("漢字漢字").show(8), "> 漢字");
        assert_eq!(Line::from("list").show(1), "> ");
    }
}

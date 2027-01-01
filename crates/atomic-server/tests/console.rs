//! Types into the console of a server in a real terminal, on Windows as well.

use portable_pty::{CommandBuilder, ExitStatus, PtySize, native_pty_system};
use std::io::{Read, Write};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::time::{Duration, Instant};

const PATIENCE: Duration = Duration::from_secs(60);
const SIZE: PtySize = PtySize { rows: 50, cols: 200, pixel_width: 0, pixel_height: 0 };

/// What somebody in front of the terminal sees. How it gets there is up to the terminal: Windows only sends what is
/// different, and may move the cursor over a space instead of sending one.
struct Screen(vt100::Parser);

impl Screen {
    fn new() -> Self {
        let [rows, cols] = [SIZE.rows, SIZE.cols].map(|n| n.try_into().unwrap());
        Self(vt100::Parser::new(rows, cols, 0))
    }

    fn lines(&self) -> Vec<String> {
        let mut lines: Vec<String> = self.0.screen().rows(0, SIZE.cols).map(|l| l.trim_end().into()).collect();
        lines.truncate(lines.iter().rposition(|l| !l.is_empty()).map_or(0, |last| last + 1));
        lines
    }

    /// Whether this is what has been typed so far, below everything else.
    fn typed(&self, line: &str) -> bool {
        self.lines().last().is_some_and(|last| last == format!("> {line}").trim_end())
    }

    fn count(&self, text: &str) -> usize {
        self.lines().iter().filter(|l| l.contains(text)).count()
    }
}

struct Console {
    keys: Box<dyn Write + Send>,
    shown: Receiver<Vec<u8>>,
    screen: Screen,
    /// The end of what came last, as a question of the terminal can arrive in two parts.
    rest: Vec<u8>,
    server: Box<dyn portable_pty::Child + Send + Sync>,
    _terminal: Box<dyn portable_pty::MasterPty + Send>,
    root: std::path::PathBuf,
}

impl Console {
    fn open() -> Self {
        let root = std::env::temp_dir().join(format!("atomic-console-{}", uuid::Uuid::new_v4()));
        let pty = native_pty_system().openpty(SIZE).unwrap();
        let mut command = CommandBuilder::new(env!("CARGO_BIN_EXE_atomic-server"));
        command.env("TERM", "xterm");
        command.arg("--root");
        command.arg(&root);
        command.args(["--bind", "127.0.0.1:0", "--metrics-bind", "127.0.0.1:0"]);
        let server = pty.slave.spawn_command(command).unwrap();
        drop(pty.slave);
        let mut output = pty.master.try_clone_reader().unwrap();
        let (to, shown) = channel();
        std::thread::spawn(move || {
            let mut bytes = [0; 4096];
            while let Ok(n @ 1..) = output.read(&mut bytes) {
                if to.send(bytes[..n].to_vec()).is_err() {
                    break;
                }
            }
        });
        let keys = pty.master.take_writer().unwrap();
        Self { keys, shown, screen: Screen::new(), rest: Vec::new(), server, _terminal: pty.master, root }
    }

    fn press(&mut self, keys: &str) {
        self.keys.write_all(keys.as_bytes()).unwrap();
        self.keys.flush().unwrap();
    }

    /// Wait until the screen looks like this.
    #[track_caller]
    fn until(&mut self, what: &str, done: impl Fn(&Screen) -> bool) {
        const WHERE: &[u8] = b"\x1b[6n";
        let end = Instant::now() + PATIENCE;
        while !done(&self.screen) {
            match self.shown.recv_timeout(end.saturating_duration_since(Instant::now())) {
                Ok(bytes) => {
                    self.screen.0.process(&bytes);
                    self.rest.extend(bytes);
                }
                Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => {
                    panic!("the terminal never showed {what}, but {:#?}", self.screen.lines())
                }
            }
            // Windows asks the terminal where the cursor is, and waits for the answer.
            if self.rest.windows(WHERE.len()).any(|w| w == WHERE) {
                self.rest.clear();
                self.press("\u{1b}[1;1R");
            }
            self.rest.drain(..self.rest.len().saturating_sub(WHERE.len() - 1));
        }
    }

    fn until_typed(&mut self, line: &str) {
        self.until(&format!("{line:?} after the prompt"), |s| s.typed(line));
    }

    fn ended(&mut self) -> ExitStatus {
        let end = Instant::now() + PATIENCE;
        loop {
            if let Some(status) = self.server.try_wait().unwrap() {
                return status;
            }
            assert!(Instant::now() < end, "the server does not stop");
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

impl Drop for Console {
    fn drop(&mut self) {
        let _ = self.server.kill();
        let _ = self.server.wait();
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

#[test]
fn a_space_can_be_a_move_of_the_cursor() {
    let mut screen = Screen::new();
    // What Windows has sent for the prompt.
    screen.0.process(b"Ready\r\n>\x1b[K\x1b[1C");
    assert!(screen.typed("") && !screen.typed("list"));
    screen.0.process(b"lit\x1b[1Dst");
    assert!(screen.typed("list"));
}

#[test]
fn keys_arrive_and_stop_stops() {
    let mut console = Console::open();
    console.until_typed("");
    // Typed, mended with the arrows, and sent.
    console.press("lit\u{1b}[Ds");
    console.until_typed("list");
    console.press("\r");
    console.until("the answer", |s| s.count("Nobody is online") == 1 && s.typed(""));
    // The same once more from the history.
    console.press("\u{1b}[A\r");
    console.until("the second answer", |s| s.count("Nobody is online") == 2 && s.typed(""));
    console.press("stop\r");
    console.until("that it was saved", |s| s.count("Saved the game") != 0);
    assert!(console.ended().success());
}

#[test]
fn ctrl_c_stops_while_something_is_typed() {
    let mut console = Console::open();
    console.until_typed("");
    console.press("half");
    console.until_typed("half");
    console.press("\u{3}");
    console.until("that it stopped", |s| s.count("Shutdown complete") != 0);
    assert!(console.ended().success());
}

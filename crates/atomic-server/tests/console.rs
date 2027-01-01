//! Types into the console of a server in a real terminal, on Windows as well.

use portable_pty::{CommandBuilder, ExitStatus, PtySize, native_pty_system};
use std::io::{Read, Write};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::time::{Duration, Instant};

const PATIENCE: Duration = Duration::from_secs(60);

struct Console {
    keys: Box<dyn Write + Send>,
    shown: Receiver<Vec<u8>>,
    text: String,
    server: Box<dyn portable_pty::Child + Send + Sync>,
    _terminal: Box<dyn portable_pty::MasterPty + Send>,
    root: std::path::PathBuf,
}

impl Console {
    fn open() -> Self {
        let root = std::env::temp_dir().join(format!("atomic-console-{}", uuid::Uuid::new_v4()));
        let pty = native_pty_system().openpty(PtySize { rows: 50, cols: 200, ..PtySize::default() }).unwrap();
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
        Self { keys, shown, text: String::new(), server, _terminal: pty.master, root }
    }

    fn press(&mut self, keys: &str) {
        self.keys.write_all(keys.as_bytes()).unwrap();
        self.keys.flush().unwrap();
    }

    /// Wait until the terminal shows this, and forget everything up to there.
    fn until(&mut self, wanted: &str) {
        let end = Instant::now() + PATIENCE;
        loop {
            if let Some(at) = self.text.find(wanted) {
                self.text.drain(..at + wanted.len());
                return;
            }
            match self.shown.recv_timeout(end.saturating_duration_since(Instant::now())) {
                Ok(bytes) => self.text += &String::from_utf8_lossy(&bytes),
                Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => {
                    panic!("the terminal never showed {wanted:?}, but {:?}", self.text)
                }
            }
            // Windows asks the terminal where the cursor is, and waits for the answer.
            if let Some(at) = self.text.find("\u{1b}[6n") {
                self.text.drain(at..at + 4);
                self.press("\u{1b}[1;1R");
            }
        }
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
fn keys_arrive_and_stop_stops() {
    let mut console = Console::open();
    console.until("> ");
    // Typed, mended with the arrows, and sent.
    console.press("lit\u{1b}[Ds");
    console.until("list");
    console.press("\r");
    console.until("Nobody is online");
    console.until("> ");
    // The same once more from the history.
    console.press("\u{1b}[A\r");
    console.until("Nobody is online");
    console.until("> ");
    console.press("stop\r");
    console.until("Saved the game");
    assert!(console.ended().success());
}

#[test]
fn ctrl_c_stops_while_something_is_typed() {
    let mut console = Console::open();
    console.until("> ");
    console.press("half");
    console.until("half");
    console.press("\u{3}");
    console.until("Shutdown complete");
    assert!(console.ended().success());
}

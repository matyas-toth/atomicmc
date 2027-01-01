//! The log of the server, in `logs/`.
//!
//! `latest.log` has everything. In a Network, `instances/<service>/<instance>/latest.log` has what is about one
//! Instance once more. As with the Java server, each start and each new day (UTC) begin a new file, and the old one becomes
//! `2026-12-29-1.log.gz`. So does one that gets too large.
//!
//! Whoever logs only hands over a line. One thread writes the files, another one the terminal, and a third one
//! compresses old files and deletes the oldest. A terminal that stands still therefore holds up nobody.

use flate2::{Compression, write::GzEncoder};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fmt::{self, Write as _};
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufReader, Write as _};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, SyncSender, TrySendError, channel, sync_channel};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tracing::field::{Field, Visit};
use tracing::{Event, Level, Subscriber};
use tracing_subscriber::fmt::FmtContext;
use tracing_subscriber::fmt::format::{FormatEvent, FormatFields, Writer};
use tracing_subscriber::fmt::time::{FormatTime, SystemTime as Now};
use tracing_subscriber::layer::{Context, SubscriberExt};
use tracing_subscriber::registry::LookupSpan;
use tracing_subscriber::util::SubscriberInitExt;
use tracing_subscriber::{EnvFilter, Layer};

const LATEST: &str = "latest.log";
/// What the log was called when there was only one file.
const FORMER: &str = "atomic-server.log";
const DAY: u64 = 86_400;
/// Lines that may wait for the disk. Whoever logs waits as well after that, so that none is lost.
const FILE_QUEUE: usize = 8192;
/// Lines that may wait for the terminal. It misses the ones after that.
const TERMINAL_QUEUE: usize = 4096;
/// A Network can have more Instances than a process may have open files.
const OPEN_FILES: usize = 64;
const WRITER: &str = "log-files";

/// `[logs]` in `server.toml` or `network.toml`. 0 is no limit.
#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    /// Old files go after this many days.
    pub keep_days: u64,
    /// The oldest files go when all of them together have more megabytes than this.
    pub max_total_mb: u64,
    /// A new file begins when this one has so many megabytes.
    pub max_file_mb: u64,
}

impl Default for Settings {
    fn default() -> Self {
        Self { keep_days: 90, max_total_mb: 1024, max_file_mb: 50 }
    }
}

impl fmt::Display for Settings {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self { keep_days, max_total_mb, max_file_mb } = self;
        write!(f, "(keep_days {keep_days}, max_total_mb {max_total_mb}, max_file_mb {max_file_mb})")
    }
}

/// The parts of an event. The field `instance` is where it happened, and comes first.
#[derive(Default)]
struct Parts {
    instance: Option<String>,
    message: String,
    rest: String,
}

impl Parts {
    fn of(event: &Event<'_>) -> Self {
        let mut parts = Self::default();
        event.record(&mut parts);
        parts
    }
}

impl Visit for Parts {
    fn record_str(&mut self, field: &Field, value: &str) {
        match field.name() {
            "instance" => self.instance = Some(value.into()),
            "message" => self.message.push_str(value),
            _ => self.record_debug(field, &value),
        }
    }

    fn record_debug(&mut self, field: &Field, value: &dyn fmt::Debug) {
        let _ = match field.name() {
            "instance" => {
                self.instance = Some(format!("{value:?}"));
                Ok(())
            }
            "message" => write!(self.message, "{value:?}"),
            name => write!(self.rest, " {name}={value:?}"),
        };
    }
}

impl fmt::Display for Parts {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(instance) = &self.instance {
            write!(f, "[{instance}] ")?;
        }
        write!(f, "{}{}", self.message, self.rest)
    }
}

/// The same lines without files, for the legacy mode and tests of plugins.
pub struct Lines {
    pub time: bool,
}

impl<S: Subscriber + for<'a> LookupSpan<'a>, N: for<'a> FormatFields<'a> + 'static> FormatEvent<S, N> for Lines {
    fn format_event(&self, _: &FmtContext<'_, S, N>, mut to: Writer<'_>, event: &Event<'_>) -> fmt::Result {
        if self.time {
            Now.format_time(&mut to)?;
            to.write_char(' ')?;
        }
        let (level, target) = (event.metadata().level(), event.metadata().target());
        if to.has_ansi_escapes() {
            let color = match *level {
                Level::ERROR => 31,
                Level::WARN => 33,
                Level::INFO => 32,
                Level::DEBUG => 34,
                Level::TRACE => 35,
            };
            write!(to, "\u{1b}[{color}m{level:>5}\u{1b}[0m")?;
        } else {
            write!(to, "{level:>5}")?;
        }
        writeln!(to, " {target}: {}", Parts::of(event))
    }
}

pub fn filter() -> EnvFilter {
    EnvFilter::try_from_default_env().unwrap_or_else(|_| "atomic_server=info,atomic_core=info".into())
}

enum Message {
    Line { day: u64, text: String, instance: Option<String> },
    Flush(SyncSender<()>),
}

enum Shown {
    Line(String),
    /// The console begins to wait for input.
    Prompt,
    Flush(SyncSender<()>),
}

struct Log {
    files: SyncSender<Message>,
    terminal: SyncSender<Shown>,
}

static LOG: OnceLock<Log> = OnceLock::new();
static MISSED: AtomicU64 = AtomicU64::new(0);
/// The console waits for input in a terminal.
static WAITING: AtomicBool = AtomicBool::new(false);

impl Log {
    fn write(&self, level: Level, target: &str, text: &dyn fmt::Display, instance: Option<String>) -> String {
        let line = line(level, target, text);
        let _ = self.files.send(Message::Line { day: day_of(SystemTime::now()), text: line.clone(), instance });
        line
    }

    fn show(&self, line: String) {
        if let Err(TrySendError::Full(_)) = self.terminal.try_send(Shown::Line(line)) {
            MISSED.fetch_add(1, Ordering::Relaxed);
        }
    }
}

fn line(level: Level, target: &str, text: &dyn fmt::Display) -> String {
    let mut line = String::with_capacity(128);
    let _ = Now.format_time(&mut Writer::new(&mut line));
    let _ = writeln!(line, " {level:>5} {target}: {text}");
    line
}

struct ToLog;

impl<S: Subscriber> Layer<S> for ToLog {
    fn on_event(&self, event: &Event<'_>, _: Context<'_, S>) {
        let Some(log) = LOG.get() else { return };
        let mut parts = Parts::of(event);
        let text = parts.to_string();
        let line = log.write(*event.metadata().level(), event.metadata().target(), &text, parts.instance.take());
        log.show(line);
    }
}

/// Writes what still waits when it goes.
pub struct Guard;

impl Drop for Guard {
    fn drop(&mut self) {
        flush();
    }
}

/// Log into this folder and the terminal from now on. With `instances`, each one gets files of its own.
pub fn start(dir: &Path, settings: Settings, instances: bool) -> io::Result<Guard> {
    let spawn = |name: &str, run: Box<dyn FnOnce() + Send>| std::thread::Builder::new().name(name.into()).spawn(run);
    let (files, lines) = sync_channel(FILE_QUEUE);
    let (terminal, shown) = sync_channel(TERMINAL_QUEUE);
    let (tidy_up, wanted) = channel();
    let mut to = Files::open(dir, settings, instances, tidy_up)?;
    let dir = dir.to_owned();
    spawn(
        "log-tidy",
        Box::new(move || {
            while wanted.recv().is_ok() {
                while wanted.try_recv().is_ok() {}
                if let Err(e) = tidy(&dir, settings, SystemTime::now()) {
                    tracing::warn!("Could not tidy up {}: {e}", dir.display());
                }
            }
        }),
    )?;
    spawn(
        WRITER,
        Box::new(move || {
            for message in lines {
                match message {
                    Message::Line { day, text, instance } => to.write(day, &text, instance),
                    Message::Flush(done) => drop(done.send(())),
                }
            }
        }),
    )?;
    spawn("log-terminal", Box::new(move || show(&shown, io::stdout(), &WAITING)))?;
    let _ = LOG.set(Log { files, terminal });
    let before = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |panic| {
        before(panic);
        let thread = std::thread::current();
        if thread.name() != Some(WRITER) {
            let mut text = format!("thread '{}' {panic}", thread.name().unwrap_or("<unnamed>"));
            let trace = std::backtrace::Backtrace::capture();
            if trace.status() == std::backtrace::BacktraceStatus::Captured {
                let _ = write!(text, "\n{trace}");
            }
            only_in_file(Level::ERROR, "panic", &text);
        }
    }));
    tracing_subscriber::registry().with(filter()).with(ToLog).init();
    Ok(Guard)
}

/// Shows the lines, and the `> ` after them while the console waits for input.
fn show(lines: &Receiver<Shown>, mut out: impl io::Write, waiting: &AtomicBool) {
    // The `> ` is the last thing in the terminal.
    let mut prompted = false;
    while let Ok(next) = lines.recv() {
        let mut next = Some(next);
        while let Some(shown) = next {
            match shown {
                Shown::Line(line) => {
                    if std::mem::take(&mut prompted) {
                        // The line goes over the `> `, which comes again below it.
                        let _ = out.write_all(b"\r");
                    }
                    let _ = out.write_all(line.as_bytes());
                    let missed = MISSED.swap(0, Ordering::Relaxed);
                    if missed != 0 {
                        let _ = writeln!(
                            out,
                            "... {missed} lines are only in the log file, because the terminal was too slow"
                        );
                    }
                }
                // Enter has ended the line with the former one.
                Shown::Prompt => prompted = false,
                Shown::Flush(done) => {
                    let _ = out.flush();
                    let _ = done.send(());
                }
            }
            next = lines.try_recv().ok();
        }
        if !prompted && waiting.load(Ordering::Relaxed) {
            let _ = out.write_all(b"> ");
            let _ = out.flush();
            prompted = true;
        }
    }
}

/// Returns once everything said so far is in the files and, if it does not stand still, in the terminal.
pub fn flush() {
    let Some(log) = LOG.get() else { return };
    let (done, wait) = sync_channel(1);
    if log.files.send(Message::Flush(done)).is_ok() {
        let _ = wait.recv_timeout(Duration::from_secs(10));
    }
    let (done, wait) = sync_channel(1);
    if log.terminal.try_send(Shown::Flush(done)).is_ok() {
        let _ = wait.recv_timeout(Duration::from_secs(1));
    }
}

/// For what is in the terminal already.
pub fn only_in_file(level: Level, target: &str, text: &str) {
    if let Some(log) = LOG.get() {
        log.write(level, target, &text, None);
    }
}

/// The console waits for input, so the terminal shows `> ` below the last line. The log files never have it.
pub fn prompt() {
    WAITING.store(true, Ordering::Relaxed);
    if let Some(log) = LOG.get() {
        // When the terminal is too slow for this, the `> ` comes after the lines that wait already.
        let _ = log.terminal.try_send(Shown::Prompt);
    }
}

/// The console does not wait for input any more.
pub fn no_prompt() {
    WAITING.store(false, Ordering::Relaxed);
}

/// An answer of the console. The terminal shows it as it is.
pub fn answer(text: &str) {
    match LOG.get() {
        Some(log) => {
            only_in_file(Level::INFO, "console", text);
            log.show(format!("{text}\n"));
        }
        None => println!("{text}"),
    }
}

fn day_of(time: SystemTime) -> u64 {
    time.duration_since(UNIX_EPOCH).map_or(0, |t| t.as_secs() / DAY)
}

/// The date of a day since 1970, such as 2026-12-29.
fn date(day: u64) -> String {
    // http://howardhinnant.github.io/date_algorithms.html#civil_from_days
    let z = day + 719_468;
    let (era, doe) = (z / 146_097, z % 146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (d, m) = (doy - (153 * mp + 2) / 5 + 1, if mp < 10 { mp + 3 } else { mp - 9 });
    format!("{:04}-{m:02}-{d:02}", yoe + era * 400 + u64::from(m <= 2))
}

/// The date and number in `2026-12-29-1.log` or `2026-12-29-1.log.gz`. Nothing else in the folder is ours.
fn archived(name: &str) -> Option<(&str, u32)> {
    let name = name.strip_suffix(".gz").unwrap_or(name).strip_suffix(".log")?;
    let (date, n) = name.split_at_checked(10)?;
    let shape = date.bytes().enumerate().all(|(i, b)| if i == 4 || i == 7 { b == b'-' } else { b.is_ascii_digit() });
    let n = n.strip_prefix('-').filter(|n| n.bytes().all(|b| b.is_ascii_digit()))?;
    n.parse().ok().filter(|_| shape).map(|n| (date, n))
}

/// Players' messages are in there, which are not for everybody on this computer.
fn private(options: &mut OpenOptions) -> &mut OpenOptions {
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(options, 0o600);
    options
}

/// Give a finished log its name for good.
fn archive(dir: &Path, name: &str, day: u64) -> io::Result<()> {
    let date = date(day);
    let mut last = 0;
    for entry in fs::read_dir(dir)? {
        if let Some((of, n)) = entry?.file_name().to_str().and_then(archived)
            && of == date
        {
            last = last.max(n);
        }
    }
    fs::rename(dir.join(name), dir.join(format!("{date}-{}.log", last + 1)))
}

/// One `latest.log`.
struct Latest {
    dir: PathBuf,
    file: Option<File>,
    size: u64,
    day: u64,
    used: u64,
    /// Why it goes on although it should have ended. The next line comes after this.
    note: Option<String>,
}

impl Latest {
    /// What is there from the last time becomes an old file.
    fn begin(dir: PathBuf, day: u64, tidy_up: &Sender<()>) -> io::Result<Self> {
        fs::create_dir_all(&dir)?;
        let mut latest = Self { dir, file: None, size: 0, day, used: 0, note: None };
        for name in [FORMER, LATEST] {
            if let Ok(found) = fs::metadata(latest.dir.join(name))
                && found.len() != 0
            {
                latest.end(name, found.modified().map_or(day, day_of), tidy_up);
            }
        }
        Ok(latest)
    }

    /// Windows does not rename a file that another program has open, unless that program allows it. Then it stays as it
    /// is until the next attempt, because a log that goes on is better than lines that are lost.
    fn end(&mut self, name: &str, day: u64, tidy_up: &Sender<()>) {
        match archive(&self.dir, name, day) {
            Ok(()) => drop(tidy_up.send(())),
            // Somebody deleted it.
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => {
                let path = self.dir.join(name);
                self.note = Some(format!("Could not rename {}, so it stays for now: {e}", path.display()));
            }
        }
    }

    fn write(&mut self, day: u64, text: &str, max: u64, tidy_up: &Sender<()>) -> io::Result<()> {
        // Lines from around midnight can come in another order.
        let full = max != 0 && self.size + text.len() as u64 > max;
        if self.size != 0 && (day > self.day || full) {
            // Windows does not rename open files.
            self.file = None;
            // If it has to go on, the next attempt is not with the next line.
            self.size = 0;
            let ended = std::mem::replace(&mut self.day, day);
            self.end(LATEST, ended, tidy_up);
        }
        self.day = self.day.max(day);
        let file = match &mut self.file {
            Some(file) => file,
            None => {
                fs::create_dir_all(&self.dir)?;
                let path = self.dir.join(LATEST);
                let file = private(OpenOptions::new().create(true).append(true)).open(&path);
                self.file.insert(file.map_err(|e| io::Error::new(e.kind(), format!("{}: {e}", path.display())))?)
            }
        };
        let mut done = Ok(());
        if let Some(note) = self.note.take() {
            let note = line(Level::WARN, "log", &note);
            done = file.write_all(note.as_bytes());
            match LOG.get() {
                Some(log) => log.show(note),
                None => drop(io::stderr().write_all(note.as_bytes())),
            }
        }
        done = done.and_then(|()| file.write_all(text.as_bytes()));
        self.size += text.len() as u64;
        if done.is_err() {
            self.file = None;
        }
        done
    }
}

struct Files {
    dir: PathBuf,
    max: u64,
    today: u64,
    all: Latest,
    /// Those that said something today, by address.
    instances: Option<HashMap<String, Latest>>,
    tidy_up: Sender<()>,
    lines: u64,
    complained: Option<SystemTime>,
}

impl Files {
    fn open(dir: &Path, settings: Settings, instances: bool, tidy_up: Sender<()>) -> io::Result<Self> {
        let today = day_of(SystemTime::now());
        let mut all = Latest::begin(dir.to_owned(), today, &tidy_up)?;
        // A folder that cannot be written is worth knowing before the server starts.
        all.write(today, "", 0, &tidy_up)?;
        let _ = tidy_up.send(());
        Ok(Self {
            dir: dir.to_owned(),
            max: settings.max_file_mb << 20,
            today,
            all,
            instances: instances.then(HashMap::new),
            tidy_up,
            lines: 0,
            complained: None,
        })
    }

    fn write(&mut self, day: u64, text: &str, instance: Option<String>) {
        self.lines += 1;
        if day > self.today {
            self.today = day;
            self.end_instances();
        }
        let mut done = self.all.write(day, text, self.max, &self.tidy_up);
        if let Some(instance) = instance {
            done = done.and(self.write_instance(day, text, &instance));
        }
        if let Err(e) = done
            && self.complained.is_none_or(|t| t.elapsed().is_ok_and(|t| t.as_secs() > 60))
        {
            self.complained = Some(SystemTime::now());
            eprintln!("Could not write the log in {}: {e}", self.dir.display());
        }
    }

    fn write_instance(&mut self, day: u64, text: &str, address: &str) -> io::Result<()> {
        let Some(instances) = &mut self.instances else { return Ok(()) };
        // Names of Services and Instances are simple. Anything else is no address.
        let simple =
            |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'));
        let Some((service, name)) = address.split_once('/').filter(|(s, n)| simple(s) && simple(n)) else {
            return Ok(());
        };
        if instances.get(address).is_none_or(|i| i.file.is_none())
            && instances.values().filter(|i| i.file.is_some()).count() >= OPEN_FILES
            && let Some(idle) = instances.values_mut().filter(|i| i.file.is_some()).min_by_key(|i| i.used)
        {
            idle.file = None;
        }
        if !instances.contains_key(address) {
            let dir = self.dir.join("instances").join(service).join(name);
            instances.insert(address.to_owned(), Latest::begin(dir, day, &self.tidy_up)?);
        }
        let latest = instances.get_mut(address).expect("it is there now");
        latest.used = self.lines;
        latest.write(day, text, self.max, &self.tidy_up)
    }

    /// Yesterday's files are done, also those of Instances that say nothing any more.
    fn end_instances(&mut self) {
        for (_, mut latest) in self.instances.iter_mut().flat_map(HashMap::drain) {
            latest.file = None;
            if let Err(e) = archive(&latest.dir, LATEST, latest.day) {
                eprintln!("Could not archive the log in {}: {e}", latest.dir.display());
            }
        }
        let _ = self.tidy_up.send(());
    }
}

struct Old {
    path: PathBuf,
    size: u64,
    modified: SystemTime,
    /// Somebody writes into it.
    open: bool,
}

/// Compress what is finished, and delete what is too old or too much.
fn tidy(dir: &Path, settings: Settings, now: SystemTime) -> io::Result<()> {
    let sub = |dir: &Path| -> Vec<PathBuf> {
        let entries = fs::read_dir(dir).into_iter().flatten().flatten();
        entries.filter(|e| e.file_type().is_ok_and(|t| t.is_dir())).map(|e| e.path()).collect()
    };
    let services = sub(&dir.join("instances"));
    let instances: Vec<PathBuf> = services.iter().flat_map(|s| sub(s)).collect();
    let mut found = Vec::new();
    let mut problem = Ok(());
    for folder in std::iter::once(dir).chain(instances.iter().map(PathBuf::as_path)) {
        for entry in fs::read_dir(folder)?.flatten() {
            let (mut path, name) = (entry.path(), entry.file_name());
            let Some(name) = name.to_str() else { continue };
            if name.strip_suffix(".tmp").is_some_and(|n| n.ends_with(".gz") && archived(n).is_some()) {
                let _ = fs::remove_file(path);
                continue;
            }
            if name != LATEST && archived(name).is_none() {
                continue;
            }
            if name != LATEST && name.ends_with(".log") {
                match compress(&path) {
                    Ok(to) => path = to,
                    Err(e) => problem = Err(e),
                }
            }
            let Ok(data) = fs::metadata(&path) else { continue };
            let modified = data.modified()?;
            // Those of Instances that are gone would stay forever. The others are at most from yesterday.
            let gone = folder != dir && now.duration_since(modified).is_ok_and(|t| t.as_secs() > 2 * DAY);
            found.push(Old { path, size: data.len(), modified, open: name == LATEST && !gone });
        }
    }
    // A file that was compressed just before can be in the folder under both names.
    found.sort_by(|a, b| (a.modified, &a.path).cmp(&(b.modified, &b.path)));
    found.dedup_by(|a, b| a.path == b.path);
    let mut total: u64 = found.iter().map(|f| f.size).sum();
    for old in found.iter().filter(|f| !f.open) {
        let age = now.duration_since(old.modified).unwrap_or_default().as_secs();
        let stale = settings.keep_days != 0 && age > settings.keep_days.saturating_mul(DAY);
        if stale || settings.max_total_mb != 0 && total > settings.max_total_mb << 20 {
            fs::remove_file(&old.path)?;
            total -= old.size;
        }
    }
    // These fail as long as there is something inside.
    for folder in instances.iter().chain(&services) {
        let _ = fs::remove_dir(folder);
    }
    problem
}

fn compress(path: &Path) -> io::Result<PathBuf> {
    let with = |end: &str| {
        let mut name = path.as_os_str().to_owned();
        name.push(end);
        PathBuf::from(name)
    };
    let (temp, to) = (with(".gz.tmp"), with(".gz"));
    let from = File::open(path)?;
    let modified = from.metadata()?.modified()?;
    let file = private(OpenOptions::new().create(true).write(true).truncate(true)).open(&temp)?;
    let mut out = GzEncoder::new(io::BufWriter::new(file), Compression::default());
    io::copy(&mut BufReader::with_capacity(1 << 16, from), &mut out)?;
    let file = out.finish()?.into_inner().map_err(io::IntoInnerError::into_error)?;
    // It is as old as what is in it.
    file.set_modified(modified)?;
    file.sync_all()?;
    drop(file);
    fs::rename(temp, &to)?;
    fs::remove_file(path)?;
    Ok(to)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    const TODAY: u64 = 20_816;

    /// What the terminal shows for these, when all of them are there at once.
    fn shown(waiting: bool, all: Vec<Shown>) -> String {
        let (to, lines) = channel();
        all.into_iter().for_each(|one| to.send(one).unwrap());
        drop(to);
        let mut out = Vec::new();
        show(&lines, &mut out, &AtomicBool::new(waiting));
        String::from_utf8(out).unwrap()
    }

    #[test]
    fn the_prompt_comes_once_after_the_last_line() {
        let line = |text: &str| Shown::Line(format!("{text}\n"));
        assert_eq!(shown(true, vec![line("a"), Shown::Prompt, line("b")]), "a\nb\n> ");
        assert_eq!(shown(false, vec![line("a"), line("b")]), "a\nb\n");
    }

    #[test]
    fn a_line_goes_over_the_prompt_and_the_prompt_comes_again() {
        /// Everything written, one message for each time the terminal is flushed.
        struct Out(Vec<u8>, Sender<String>);
        impl io::Write for Out {
            fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
                self.0.extend(bytes);
                Ok(bytes.len())
            }
            fn flush(&mut self) -> io::Result<()> {
                let _ = self.1.send(String::from_utf8(std::mem::take(&mut self.0)).unwrap());
                Ok(())
            }
        }
        let (to, lines) = channel();
        let (out, written) = channel();
        let shows = std::thread::spawn(move || show(&lines, Out(Vec::new(), out), &AtomicBool::new(true)));
        let next = || written.recv_timeout(Duration::from_secs(10)).unwrap();
        to.send(Shown::Prompt).unwrap();
        assert_eq!(next(), "> ");
        to.send(Shown::Line("Bob joined the game\n".into())).unwrap();
        assert_eq!(next(), "\rBob joined the game\n> ");
        // Enter without a command.
        to.send(Shown::Prompt).unwrap();
        assert_eq!(next(), "> ");
        drop(to);
        shows.join().unwrap();
    }

    struct Folder(PathBuf);

    impl Folder {
        fn new() -> Self {
            let dir = std::env::temp_dir().join(format!("atomic-log-{}", uuid::Uuid::new_v4()));
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        /// Every file and what is in it.
        fn all(&self) -> Vec<(String, String)> {
            fn walk(root: &Path, dir: &Path, found: &mut Vec<(String, String)>) {
                for path in fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()) {
                    if path.is_dir() {
                        walk(root, &path, found);
                        continue;
                    }
                    let mut text = String::new();
                    if path.extension().is_some_and(|e| e == "gz") {
                        flate2::read::GzDecoder::new(File::open(&path).unwrap()).read_to_string(&mut text).unwrap();
                    } else {
                        text = fs::read_to_string(&path).unwrap();
                    }
                    let name = path.strip_prefix(root).unwrap().to_str().unwrap().replace('\\', "/");
                    found.push((name, text));
                }
            }
            let mut found = Vec::new();
            walk(&self.0, &self.0, &mut found);
            found.sort();
            found
        }

        fn names(&self) -> Vec<String> {
            self.all().into_iter().map(|(name, _)| name).collect()
        }

        fn put(&self, name: &str, size: usize, days_ago: u64) {
            let path = self.0.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            let mut file = File::create(path).unwrap();
            file.write_all(&vec![b'x'; size]).unwrap();
            file.set_modified(SystemTime::now() - Duration::from_secs(days_ago * DAY)).unwrap();
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn files(folder: &Folder, instances: bool) -> Files {
        let mut files = Files::open(&folder.0, Settings::default(), instances, channel().0).unwrap();
        (files.today, files.all.day) = (TODAY, TODAY);
        files
    }

    fn pairs(all: &[(String, String)]) -> Vec<(&str, &str)> {
        all.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect()
    }

    #[test]
    fn days_have_dates() {
        let days = [(0, "1970-01-01"), (11_016, "2000-02-29"), (TODAY, "2026-12-29"), (TODAY + 3, "2027-01-01")];
        days.into_iter().for_each(|(day, text)| assert_eq!(date(day), text));
    }

    #[test]
    fn only_old_logs_are_ours() {
        assert_eq!(archived("2026-12-29-1.log"), Some(("2026-12-29", 1)));
        assert_eq!(archived("2026-12-29-12.log.gz"), Some(("2026-12-29", 12)));
        for other in [
            "latest.log",
            "2026-12-29.log",
            "2026-12-29-.log",
            "2026-12-29-+1.log",
            "2026-12-29-1.txt",
            "notes-from-1.log",
            "ä026-12-29-1.log",
        ] {
            assert_eq!(archived(other), None, "{other}");
        }
    }

    #[test]
    fn a_new_day_and_a_full_file_begin_a_new_one() {
        let folder = Folder::new();
        let mut log = files(&folder, false);
        log.max = 10;
        for (day, text) in
            [(TODAY, "one\n"), (TODAY, "two\n"), (TODAY, "three\n"), (TODAY + 1, "four\n"), (TODAY, "late\n")]
        {
            log.write(day, text, Some("survival/main".into()));
        }
        let all = folder.all();
        let expected =
            [("2026-12-29-1.log", "one\ntwo\n"), ("2026-12-29-2.log", "three\n"), ("latest.log", "four\nlate\n")];
        assert_eq!(pairs(&all), expected);
    }

    #[test]
    fn a_start_keeps_what_was_there() {
        let folder = Folder::new();
        fs::write(folder.0.join(FORMER), "former\n").unwrap();
        files(&folder, false).write(TODAY, "one\n", None);
        files(&folder, false).write(TODAY, "two\n", None);
        // Nothing was said this time.
        drop(files(&folder, false));
        tidy(&folder.0, Settings::default(), SystemTime::now()).unwrap();
        let day = date(day_of(SystemTime::now()));
        let all = folder.all();
        let names = [1, 2, 3].map(|n| format!("{day}-{n}.log.gz"));
        let expected = [(names[0].as_str(), "former\n"), (&names[1], "one\n"), (&names[2], "two\n"), (LATEST, "")];
        assert_eq!(pairs(&all), expected);
    }

    /// Keeps the logs in the folder from being renamed. They can still be written.
    #[cfg(windows)]
    fn hold(folder: &Folder) -> File {
        use std::os::windows::fs::OpenOptionsExt;
        // FILE_SHARE_READ and FILE_SHARE_WRITE, but not FILE_SHARE_DELETE.
        OpenOptions::new().read(true).share_mode(3).open(folder.0.join(LATEST)).unwrap()
    }

    #[cfg(unix)]
    fn hold(folder: &Folder) -> impl Drop {
        use std::os::unix::fs::PermissionsExt;
        struct Held(PathBuf);
        impl Drop for Held {
            fn drop(&mut self) {
                fs::set_permissions(&self.0, fs::Permissions::from_mode(0o700)).unwrap();
            }
        }
        fs::set_permissions(&folder.0, fs::Permissions::from_mode(0o500)).unwrap();
        Held(folder.0.clone())
    }

    /// The lines without the notes that a file could not be renamed, and how many notes there were.
    fn without_notes(text: &str) -> (String, usize) {
        let (notes, lines): (Vec<_>, Vec<_>) = text.split_inclusive('\n').partition(|l| l.contains("Could not rename"));
        (lines.concat(), notes.len())
    }

    #[test]
    fn a_file_that_cannot_be_renamed_goes_on() {
        let folder = Folder::new();
        files(&folder, false).write(TODAY, "before\n", None);
        let held = hold(&folder);
        if cfg!(unix) && File::create(folder.0.join("probe")).is_ok() {
            return; // Nothing is forbidden to root.
        }
        let mut log = files(&folder, false);
        log.max = 10;
        for (day, text) in [(TODAY, "one\n"), (TODAY, "two\n"), (TODAY, "three\n"), (TODAY + 1, "four\n")] {
            log.write(day, text, None);
        }
        let all = folder.all();
        assert_eq!(folder.names(), [LATEST]);
        // At the start, when it was full, and at midnight.
        assert_eq!(without_notes(&all[0].1), ("before\none\ntwo\nthree\nfour\n".into(), 3));
        drop(held);
        log.write(TODAY + 2, "five\n", None);
        let all = folder.all();
        assert_eq!(folder.names(), ["2026-12-30-1.log", LATEST]);
        assert_eq!(without_notes(&all[0].1).0, "before\none\ntwo\nthree\nfour\n");
        assert_eq!(all[1].1, "five\n");
    }

    #[test]
    fn a_deleted_file_begins_again() {
        let folder = Folder::new();
        let mut log = files(&folder, false);
        log.write(TODAY, "one\n", None);
        log.all.file = None;
        fs::remove_file(folder.0.join(LATEST)).unwrap();
        log.write(TODAY + 1, "two\n", None);
        assert_eq!(pairs(&folder.all()), [(LATEST, "two\n")]);
    }

    #[test]
    fn instances_have_logs_of_their_own() {
        let folder = Folder::new();
        let mut log = files(&folder, true);
        let mut say = |day, text, instance: &str| log.write(day, text, Some(instance.into()));
        say(TODAY, "a\n", "survival/main");
        say(TODAY, "b\n", "lobby/main");
        say(TODAY, "c\n", "../../etc");
        say(TODAY, "d\n", "play.example.com");
        say(TODAY + 1, "e\n", "lobby/main");
        let all = folder.all();
        let expected = [
            ("2026-12-29-1.log", "a\nb\nc\nd\n"),
            ("instances/lobby/main/2026-12-29-1.log", "b\n"),
            ("instances/lobby/main/latest.log", "e\n"),
            ("instances/survival/main/2026-12-29-1.log", "a\n"),
            ("latest.log", "e\n"),
        ];
        assert_eq!(pairs(&all), expected);
    }

    #[test]
    fn many_instances_need_few_open_files() {
        let folder = Folder::new();
        let mut log = files(&folder, true);
        for round in 0..2 {
            for i in 0..OPEN_FILES + 20 {
                log.write(TODAY, &format!("{round}\n"), Some(format!("arena/a{i}")));
                let open = log.instances.as_ref().unwrap().values().filter(|i| i.file.is_some()).count();
                assert!(open <= OPEN_FILES);
            }
        }
        let all = folder.all();
        assert_eq!(all.len(), OPEN_FILES + 21);
        assert!(all.iter().filter(|(name, _)| name != LATEST).all(|(_, text)| text == "0\n1\n"));
    }

    #[test]
    fn the_oldest_go_first() {
        let folder = Folder::new();
        folder.put("latest.log", 1 << 19, 200);
        folder.put("notes.txt", 10, 200);
        folder.put("2026-01-01-1.log.gz.tmp", 10, 0);
        folder.put("instances/arena/gone/latest.log", 10, 100);
        folder.put("instances/arena/quiet/latest.log", 10, 1);
        let settings = Settings { keep_days: 90, max_total_mb: 1, max_file_mb: 0 };
        for (name, days) in
            [("2026-12-20-1.log.gz", 9), ("instances/lobby/main/2026-12-21-1.log.gz", 8), ("2026-12-22-1.log.gz", 7)]
        {
            folder.put(name, 1 << 18, days);
        }
        folder.put("2026-09-01-1.log.gz", 1, 91);
        let left = |folder: &Folder| {
            let mut names = Vec::new();
            for f in ["", "instances/arena/gone", "instances/arena/quiet", "instances/lobby/main"] {
                let entries = fs::read_dir(folder.0.join(f)).into_iter().flatten().flatten();
                names.extend(entries.filter(|e| e.path().is_file()).map(|e| e.file_name().into_string().unwrap()));
            }
            names.sort();
            names
        };
        tidy(&folder.0, settings, SystemTime::now()).unwrap();
        // Half a megabyte is in use, and with the few bytes of the quiet Instance only one of the quarters fits as well.
        assert_eq!(left(&folder), ["2026-12-22-1.log.gz", "latest.log", "latest.log", "notes.txt"]);
        assert!(!folder.0.join("instances/arena/gone").exists() && !folder.0.join("instances/lobby").exists());
        tidy(&folder.0, Settings { keep_days: 0, max_total_mb: 0, max_file_mb: 0 }, SystemTime::now()).unwrap();
        assert_eq!(left(&folder).len(), 4);
    }

    #[test]
    fn an_old_file_keeps_its_age() {
        let folder = Folder::new();
        folder.put("2026-12-01-1.log", 1000, 20);
        tidy(&folder.0, Settings::default(), SystemTime::now()).unwrap();
        assert_eq!(folder.names(), ["2026-12-01-1.log.gz"]);
        let data = fs::metadata(folder.0.join("2026-12-01-1.log.gz")).unwrap();
        assert_eq!(data.modified().unwrap().elapsed().unwrap().as_secs() / DAY, 20);
        assert!(data.len() < 100);
    }
}

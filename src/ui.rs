//! Console output: status lines on stderr, progress bars, verbosity. With
//! `--json` the same calls become events on stdout (see [`crate::json`]).

use crate::json;
use indicatif::{MultiProgress, ProgressBar, ProgressDrawTarget, ProgressStyle};
use serde_json::json;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Verbosity {
    Quiet,
    Normal,
    Verbose,
}

static VERBOSITY: OnceLock<Verbosity> = OnceLock::new();
static MULTI: OnceLock<MultiProgress> = OnceLock::new();

pub fn init(verbosity: Verbosity) {
    let _ = VERBOSITY.set(verbosity);
}

pub fn verbosity() -> Verbosity {
    *VERBOSITY.get().unwrap_or(&Verbosity::Normal)
}

fn multi() -> &'static MultiProgress {
    MULTI.get_or_init(|| {
        let target = if verbosity() == Verbosity::Quiet || json::enabled() {
            ProgressDrawTarget::hidden()
        } else {
            ProgressDrawTarget::stderr()
        };
        MultiProgress::with_draw_target(target)
    })
}

fn line(verb: &str, msg: &str, detail: bool) {
    if json::enabled() {
        json::event(json!({"type": "status", "verb": verb, "message": msg, "detail": detail}));
        return;
    }
    // Cargo-style: right-aligned bold verb, then the message.
    let text = format!("\x1b[1;32m{verb:>12}\x1b[0m {msg}");
    let text = if supports_color() {
        text
    } else {
        format!("{verb:>12} {msg}")
    };
    emit(text);
}

/// Print a line to stderr. On a terminal it goes through the progress
/// manager so bars are not torn; elsewhere (pipes, CI logs) indicatif would
/// drop it, so it is written directly.
fn emit(text: String) {
    use std::io::IsTerminal;
    if std::io::stderr().is_terminal() {
        let _ = multi().println(text);
    } else {
        eprintln!("{text}");
    }
}

fn supports_color() -> bool {
    use std::io::IsTerminal;
    std::env::var_os("NO_COLOR").is_none() && std::io::stderr().is_terminal()
}

/// A step that is happening or done, e.g. `status("Installing", "ESP-IDF 6.0.3")`.
pub fn status(verb: &str, msg: impl AsRef<str>) {
    if verbosity() >= Verbosity::Normal {
        line(verb, msg.as_ref(), false);
    }
}

/// Detail shown only with `-v`.
pub fn detail(verb: &str, msg: impl AsRef<str>) {
    if verbosity() >= Verbosity::Verbose {
        line(verb, msg.as_ref(), true);
    }
}

pub fn warn(msg: impl AsRef<str>) {
    if json::enabled() {
        json::event(json!({"type": "warning", "message": msg.as_ref(), "help": null}));
        return;
    }
    let text = if supports_color() {
        format!("\x1b[1;33mwarning\x1b[0m: {}", msg.as_ref())
    } else {
        format!("warning: {}", msg.as_ref())
    };
    emit(text);
}

/// A byte-count progress bar.
pub fn bytes_bar(len: u64, label: impl Into<String>) -> Progress {
    let label = label.into();
    let bar = multi().add(ProgressBar::new(len));
    bar.set_style(
        ProgressStyle::with_template(
            "{prefix:>12.cyan.bold} [{bar:30}] {bytes:>10}/{total_bytes:10} {wide_msg}",
        )
        .expect("valid template")
        .progress_chars("=> "),
    );
    bar.set_prefix("Downloading");
    bar.set_message(label.clone());
    Progress::new(bar, format!("Downloading {label}"), Some(len), "bytes")
}

/// A percentage bar for counts that are not bytes.
pub fn bar(len: u64, prefix: &'static str, label: impl Into<String>) -> Progress {
    let label = label.into();
    let bar = multi().add(ProgressBar::new(len));
    bar.set_style(
        ProgressStyle::with_template("{prefix:>12.cyan.bold} [{bar:30}] {percent:>3}% {wide_msg}")
            .expect("valid template")
            .progress_chars("=> "),
    );
    bar.set_prefix(prefix);
    bar.set_message(label.clone());
    Progress::new(bar, format!("{prefix} {label}"), Some(len), "items")
}

/// A progress bar on the terminal, or `progress` events with `--json`.
pub struct Progress {
    bar: ProgressBar,
    events: Option<ProgressEvents>,
}

struct ProgressEvents {
    id: String,
    label: Mutex<String>,
    done: AtomicU64,
    total: Option<u64>,
    unit: &'static str,
    last: Mutex<Option<Instant>>,
}

/// Events for one bar at most this often; the last one is always sent.
const PROGRESS_EVERY: Duration = Duration::from_millis(250);

impl Progress {
    fn new(bar: ProgressBar, label: String, total: Option<u64>, unit: &'static str) -> Progress {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let events = json::enabled().then(|| ProgressEvents {
            id: format!("p{}", NEXT.fetch_add(1, Ordering::Relaxed)),
            label: Mutex::new(label),
            done: AtomicU64::new(0),
            total,
            unit,
            last: Mutex::new(None),
        });
        let p = Progress { bar, events };
        p.emit(false);
        p
    }

    /// Counts nothing anywhere: for a step too small to show.
    pub fn hidden() -> Progress {
        Progress {
            bar: ProgressBar::hidden(),
            events: None,
        }
    }

    pub fn inc(&self, n: u64) {
        self.bar.inc(n);
        if let Some(e) = &self.events {
            e.done.fetch_add(n, Ordering::Relaxed);
            self.emit(false);
        }
    }

    pub fn set_position(&self, n: u64) {
        self.bar.set_position(n);
        if let Some(e) = &self.events {
            e.done.store(n, Ordering::Relaxed);
            self.emit(false);
        }
    }

    pub fn set_message(&self, msg: impl Into<String>) {
        let msg = msg.into();
        if let Some(e) = &self.events {
            *e.label.lock().unwrap_or_else(|p| p.into_inner()) = msg.clone();
            self.emit(false);
        }
        self.bar.set_message(msg);
    }

    pub fn finish_and_clear(&self) {
        self.bar.finish_and_clear();
        self.emit(true);
    }

    fn emit(&self, finished: bool) {
        let Some(e) = &self.events else { return };
        {
            let mut last = e.last.lock().unwrap_or_else(|p| p.into_inner());
            let now = Instant::now();
            if !finished && last.is_some_and(|l| now.duration_since(l) < PROGRESS_EVERY) {
                return;
            }
            *last = Some(now);
        }
        let label = e.label.lock().unwrap_or_else(|p| p.into_inner()).clone();
        json::event(json!({
            "type": "progress",
            "id": e.id,
            "label": label,
            "done": e.done.load(Ordering::Relaxed),
            "total": e.total,
            "unit": e.unit,
            "finished": finished,
        }));
    }
}

/// Route the `log` records of libraries (reqwest, …) to `-v` detail lines.
pub fn install_logger() {
    struct Logger;
    impl log::Log for Logger {
        fn enabled(&self, m: &log::Metadata<'_>) -> bool {
            m.level() <= log::Level::Info && verbosity() >= Verbosity::Verbose
        }
        fn log(&self, r: &log::Record<'_>) {
            if self.enabled(r.metadata()) {
                line(
                    r.target().split("::").next().unwrap_or("log"),
                    &r.args().to_string(),
                    true,
                );
            }
        }
        fn flush(&self) {}
    }
    static LOGGER: Logger = Logger;
    if log::set_logger(&LOGGER).is_ok() {
        log::set_max_level(log::LevelFilter::Info);
    }
}

/// A spinner for steps without a measurable size.
pub fn spinner(label: impl Into<String>) -> Progress {
    let label = label.into();
    let bar = multi().add(ProgressBar::new_spinner());
    bar.set_style(
        ProgressStyle::with_template("{prefix:>12.cyan.bold} {spinner} {wide_msg}")
            .expect("valid template"),
    );
    bar.set_prefix("Working");
    bar.set_message(label.clone());
    if !json::enabled() {
        bar.enable_steady_tick(Duration::from_millis(120));
    }
    Progress::new(bar, label, None, "items")
}

/// Human-readable byte count.
pub fn bytes(n: u64) -> String {
    indicatif::HumanBytes(n).to_string()
}

/// The output of a failed step that was captured: as `log` events with
/// `--json` (returning an empty suffix), else as `:\n<output>` for the
/// error message.
pub fn failed_output(tool: &str, output: &str) -> String {
    let output = output.trim_end();
    if output.is_empty() {
        return String::new();
    }
    if json::enabled() {
        for line in output.lines().filter(|l| !l.trim().is_empty()) {
            json::event(json!({"type": "log", "tool": tool, "stream": "stderr", "line": line}));
        }
        return String::new();
    }
    format!(":\n{output}")
}

/// How [`run`] treats a tool's output.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Output {
    /// Every line is shown (to the terminal, or as `log` events).
    Shown,
    /// ninja through `cmake --build`: with `--json`, its status lines become
    /// `progress` events (kept as `log` too with `-v`).
    Ninja,
}

/// Prefix ninja is told to put on status lines (`NINJA_STATUS`), so they
/// can be told apart from what the commands print.
const NINJA_MARK: &str = "\u{1f}idf-next ";

/// Run an upstream tool with its output on the terminal, or, with `--json`,
/// as `log` events.
pub fn run(
    cmd: &mut std::process::Command,
    tool: &str,
    output: Output,
) -> std::io::Result<std::process::ExitStatus> {
    use std::process::Stdio;
    detail("Running", format!("{cmd:?}"));
    if !json::enabled() {
        return cmd.status();
    }
    if output == Output::Ninja {
        cmd.env("NINJA_STATUS", format!("{NINJA_MARK}%f/%t "));
    }
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let out = child.stdout.take().expect("piped");
    let err = child.stderr.take().expect("piped");
    let compile = Mutex::new(Compile::default());
    std::thread::scope(|s| {
        s.spawn(|| forward(out, tool, "stdout", output, &compile));
        s.spawn(|| forward(err, tool, "stderr", output, &compile));
    });
    let status = child.wait()?;
    let c = compile.into_inner().unwrap_or_else(|p| p.into_inner());
    if c.total > 0 {
        c.emit(true);
    }
    Ok(status)
}

/// Compile progress from ninja's status lines. Nested builds (the bootloader
/// subproject) print their own `[n/m]`; only the largest `m` seen counts.
#[derive(Default)]
struct Compile {
    done: u64,
    total: u64,
    last: Option<Instant>,
}

impl Compile {
    fn update(&mut self, done: u64, total: u64) {
        if total < self.total {
            return;
        }
        if total > self.total {
            self.total = total;
            self.done = 0;
        }
        self.done = self.done.max(done);
        let now = Instant::now();
        if self
            .last
            .is_none_or(|l| now.duration_since(l) >= PROGRESS_EVERY)
        {
            self.last = Some(now);
            self.emit(false);
        }
    }

    fn emit(&self, finished: bool) {
        json::event(json!({
            "type": "progress",
            "id": "compile",
            "label": "Compiling",
            "done": if finished { self.total } else { self.done },
            "total": self.total,
            "unit": "items",
            "finished": finished,
        }));
    }
}

fn forward(
    mut from: impl std::io::Read,
    tool: &str,
    stream: &str,
    output: Output,
    compile: &Mutex<Compile>,
) {
    let mut pending = Vec::new();
    let mut buf = [0u8; 8192];
    let line = |bytes: &[u8]| {
        let text = String::from_utf8_lossy(bytes);
        let text = text.trim_end();
        if text.is_empty() {
            return;
        }
        if output == Output::Ninja
            && let Some(rest) = text.strip_prefix(NINJA_MARK)
        {
            if let Some((done, total)) = rest
                .split_once(' ')
                .and_then(|(n, _)| n.split_once('/'))
                .and_then(|(d, t)| Some((d.parse().ok()?, t.parse().ok()?)))
            {
                compile
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .update(done, total);
            }
            if verbosity() < Verbosity::Verbose {
                return;
            }
            let line = rest.split_once(' ').map_or(rest, |(_, l)| l);
            json::event(json!({"type": "log", "tool": tool, "stream": stream, "line": line}));
            return;
        }
        json::event(json!({"type": "log", "tool": tool, "stream": stream, "line": text}));
    };
    loop {
        let n = match from.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => n,
        };
        pending.extend_from_slice(&buf[..n]);
        while let Some(i) = pending.iter().position(|&b| b == b'\n' || b == b'\r') {
            line(&pending[..i]);
            pending.drain(..=i);
        }
    }
    line(&pending);
}

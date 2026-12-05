//! `--json`: NDJSON events on stdout (see docs/json.md). This module owns
//! the wire format: writing events, the `start` and `result` lines, and
//! turning a miette report into the `error` object.

use miette::Diagnostic;
use serde::Serialize;
use serde_json::{Value, json};
use std::io::Write;
use std::path::Path;
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

/// Bumped only when a field is removed or changes meaning.
pub const SCHEMA: u32 = 1;

static ENABLED: OnceLock<bool> = OnceLock::new();
static STARTED: OnceLock<Instant> = OnceLock::new();
static DATA: Mutex<Option<Value>> = Mutex::new(None);

pub fn enable() {
    let _ = ENABLED.set(true);
    let _ = STARTED.set(Instant::now());
}

pub fn enabled() -> bool {
    *ENABLED.get().unwrap_or(&false)
}

/// Write one event line. Lines are written whole under stdout's lock, so
/// events from reader threads never interleave.
pub fn event(v: Value) {
    // `type` first, so a reader (or a person) sees what a line is at once.
    #[derive(Serialize)]
    struct Event<'a> {
        #[serde(rename = "type")]
        kind: &'a Value,
        #[serde(flatten)]
        rest: serde_json::Map<String, Value>,
    }
    let Value::Object(mut rest) = v else {
        unreachable!("events are objects")
    };
    let kind = rest.remove("type").unwrap_or(Value::Null);
    let mut line = serde_json::to_vec(&Event { kind: &kind, rest }).expect("events serialize");
    line.push(b'\n');
    let mut out = std::io::stdout().lock();
    let _ = out.write_all(&line);
    let _ = out.flush();
}

pub fn start(command: &str, project: Option<&Path>, target: Option<&str>, profile: Option<&str>) {
    event(json!({
        "type": "start",
        "schema": SCHEMA,
        "idf_next": env!("CARGO_PKG_VERSION"),
        "command": command,
        "project": project,
        "target": target,
        "profile": profile,
    }));
}

/// The `data` of the final `result`.
pub fn set_data(data: &impl Serialize) {
    let value = serde_json::to_value(data).expect("results serialize");
    *DATA.lock().unwrap_or_else(|e| e.into_inner()) = Some(value);
}

/// Give a command's result to whoever reads it: as `data` in JSON mode,
/// through `human` otherwise.
pub fn output<T: Serialize>(data: &T, human: impl FnOnce(&T)) {
    if enabled() {
        set_data(data);
    } else {
        human(data);
    }
}

pub fn artifact(kind: &str, path: &Path) {
    if enabled() {
        let bytes = std::fs::metadata(path).map(|m| m.len()).ok();
        event(json!({"type": "artifact", "kind": kind, "path": path, "bytes": bytes}));
    }
}

/// Emit the `result` line for how the command ended and exit with the
/// matching code.
pub fn finish(outcome: miette::Result<()>) -> ! {
    let elapsed = STARTED.get().map_or(0, |s| s.elapsed().as_millis() as u64);
    let code = match &outcome {
        Ok(()) => 0,
        Err(report) if report.downcast_ref::<Unsupported>().is_some() => 2,
        Err(_) => 1,
    };
    let mut result = json!({
        "type": "result",
        "ok": outcome.is_ok(),
        "exit_code": code,
        "elapsed_ms": elapsed,
    });
    match &outcome {
        Ok(()) => {
            let data = DATA.lock().unwrap_or_else(|e| e.into_inner()).take();
            result["data"] = data.unwrap_or_else(|| json!({}));
        }
        Err(report) => {
            let mut error = error_value(report);
            // What the command found before it failed (e.g. doctor's checks).
            if error["data"].is_null()
                && let Some(data) = DATA.lock().unwrap_or_else(|e| e.into_inner()).take()
            {
                error["data"] = data;
            }
            result["error"] = error;
        }
    }
    event(result);
    std::process::exit(code)
}

/// A command-line usage error: the only output is a `result` line.
pub fn usage_error(err: &clap::Error) -> ! {
    // clap's text: the error line, `tip:` lines, then usage. Keep the first
    // two; the usage is what `--help` is for.
    let text = err.render().to_string();
    let mut lines = text.lines().map(str::trim).filter(|l| !l.is_empty());
    let first = lines.next().unwrap_or_default();
    let message = first.strip_prefix("error: ").unwrap_or(first);
    let tips: Vec<&str> = lines.filter_map(|l| l.strip_prefix("tip: ")).collect();
    let help = if tips.is_empty() {
        "Run `idf --help` for usage.".to_owned()
    } else {
        tips.join("\n")
    };
    event(json!({
        "type": "result",
        "ok": false,
        "exit_code": 2,
        "elapsed_ms": 0,
        "error": {
            "message": message,
            "help": help, "file": null, "line": null, "column": null, "label": null,
            "causes": [], "data": null,
        },
    }));
    std::process::exit(2)
}

/// Whether `--json` is on the command line, for when clap could not parse
/// it. Arguments after `--` belong to an upstream tool.
pub fn requested_in(args: impl IntoIterator<Item = std::ffi::OsString>) -> bool {
    args.into_iter()
        .take_while(|a| a != "--")
        .any(|a| a == "--json")
}

/// A command that does not run with `--json`; exit code 2.
#[derive(Debug, thiserror::Error, Diagnostic)]
#[error("`idf {command}` does not support --json")]
#[diagnostic(code(idf::json::unsupported))]
pub struct Unsupported {
    pub command: String,
    #[help]
    pub help: Option<String>,
}

/// An error an agent can act on without reading the message: its `data`.
pub trait ErrorData {
    fn data(&self) -> Value;
}

/// Several boards and no way to ask which: the ports to choose from.
#[derive(Debug, thiserror::Error, Diagnostic)]
#[error("several boards found: {}", .ports.iter().map(|p| p.describe()).collect::<Vec<_>>().join(", "))]
#[diagnostic(help("Pick one with -p <PORT> (or set IDF_PORT)."))]
pub struct SeveralPorts {
    pub ports: Vec<crate::serial::PortChoice>,
}

impl ErrorData for SeveralPorts {
    fn data(&self) -> Value {
        json!({"ports": self.ports.iter().map(|p| json!({
            "name": p.name,
            "usb": format!("{:04x}:{:04x}", p.usb.vid, p.usb.pid),
            "kind": p.kind(),
        })).collect::<Vec<_>>()})
    }
}

pub fn error_value(report: &miette::Report) -> Value {
    let causes: Vec<String> = report.chain().skip(1).map(|e| e.to_string()).collect();
    let mut help = None;
    let mut place = None;
    let mut next: Option<&dyn Diagnostic> = Some(report.as_ref());
    while let Some(d) = next {
        if help.is_none() {
            help = d.help().map(|h| h.to_string());
        }
        if place.is_none() {
            place = location(d);
        }
        next = d.diagnostic_source();
    }
    let (file, line, column, label) = place.unwrap_or_default();
    let data = report
        .downcast_ref::<SeveralPorts>()
        .map(ErrorData::data)
        .unwrap_or(Value::Null);
    json!({
        "message": report.to_string(),
        "help": help,
        "file": file,
        "line": line,
        "column": column,
        "label": label,
        "causes": causes,
        "data": data,
    })
}

type Place = (Option<String>, Option<usize>, Option<usize>, Option<String>);

/// File, line and column (1-based) and text of a diagnostic's first label,
/// or just the file when it has source code but no label.
fn location(d: &dyn Diagnostic) -> Option<Place> {
    let src = d.source_code()?;
    let first = d.labels().and_then(|mut l| l.next());
    let at = first.as_ref().map_or_else(|| (0, 0).into(), |l| *l.inner());
    let contents = src.read_span(&at, 0, 0).ok()?;
    let file = contents.name().map(str::to_owned);
    Some(match first {
        Some(l) => (
            file,
            Some(contents.line() + 1),
            Some(contents.column() + 1),
            l.label().map(str::to_owned),
        ),
        None => (file, None, None, None),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_json_before_double_dash() {
        let a = |s: &[&str]| requested_in(s.iter().map(std::ffi::OsString::from));
        assert!(a(&["idf", "--json", "bulid"]));
        assert!(a(&["idf", "build", "--json"]));
        assert!(!a(&["idf", "size", "--", "--json"]));
        assert!(!a(&["idf", "build"]));
    }

    #[test]
    fn error_points_at_the_file() {
        let err = crate::manifest::Manifest::parse(
            "[project]\nname = \"a\"\ntarget = \"esp32\"\nidf = \"6.0\"\n[bulid]\n",
            "/w/a/idf.toml",
        )
        .unwrap_err();
        let report = miette::Report::new(err).wrap_err("loading the project");
        let v = error_value(&report);
        assert_eq!(v["message"], "loading the project");
        assert_eq!(v["file"], "/w/a/idf.toml");
        assert_eq!(v["line"], 5);
        assert_eq!(v["column"], 2);
        assert!(
            v["label"]
                .as_str()
                .unwrap()
                .contains("unknown field `bulid`")
        );
        assert_eq!(v["causes"][0], "invalid idf.toml");
    }

    #[test]
    fn help_comes_from_the_diagnostic() {
        let report = miette::miette!(help = "Run `idf build` first.", "not built");
        let v = error_value(&report);
        assert_eq!(v["help"], "Run `idf build` first.");
        assert_eq!(v["file"], Value::Null);
    }
}

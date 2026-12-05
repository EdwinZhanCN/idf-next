//! `--json` (docs/json.md): the protocol every command keeps, and the
//! `data` of commands that run offline without an SDK.

use assert_cmd::Command;
use serde_json::Value;
use std::path::Path;

fn idf_in(home: &Path, dir: &Path) -> Command {
    let mut c = Command::cargo_bin("idf").unwrap();
    c.env("IDF_NEXT_HOME", home)
        .env("NO_COLOR", "1")
        .env_remove("IDF_PORT")
        .current_dir(dir);
    c
}

/// Run with `--json` and check the protocol: nothing on stderr, every line
/// an object with `type`, `start` first (unless clap refused the command
/// line), `result` last, and an exit code that agrees with it.
fn events(mut cmd: Command, args: &[&str]) -> (Vec<Value>, i32) {
    let out = cmd.arg("--json").args(args).output().unwrap();
    let code = out.status.code().unwrap();
    assert!(
        out.stderr.is_empty(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let lines: Vec<Value> = String::from_utf8(out.stdout)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap_or_else(|e| panic!("{e}: {l}")))
        .collect();
    let last = lines.last().expect("at least the result line");
    assert_eq!(last["type"], "result");
    assert_eq!(last["exit_code"], code);
    assert_eq!(last["ok"], code == 0);
    if lines.len() > 1 {
        assert_eq!(lines[0]["type"], "start");
        assert_eq!(lines[0]["schema"], 1);
    }
    for l in &lines {
        assert!(l["type"].is_string(), "{l}");
    }
    (lines, code)
}

fn result(lines: &[Value]) -> &Value {
    lines.last().unwrap()
}

fn new_project(home: &Path, parent: &Path, name: &str) -> std::path::PathBuf {
    idf_in(home, parent)
        .args(["new", name, "--target", "esp32c3"])
        .assert()
        .success();
    parent.join(name)
}

#[test]
fn type_comes_first() {
    let home = tempfile::tempdir().unwrap();
    let out = idf_in(home.path(), home.path())
        .args(["--json", "target", "list"])
        .output()
        .unwrap();
    for line in String::from_utf8(out.stdout).unwrap().lines() {
        assert!(line.starts_with("{\"type\":"), "{line}");
    }
}

#[test]
fn target_list() {
    let home = tempfile::tempdir().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let root = new_project(home.path(), dir.path(), "blink");
    let (lines, code) = events(idf_in(home.path(), &root), &["target", "list"]);
    assert_eq!(code, 0);
    let start = &lines[0];
    assert_eq!(start["command"], "target list");
    assert_eq!(start["target"], "esp32c3");
    assert_eq!(start["profile"], "dev");
    assert_eq!(
        Path::new(start["project"].as_str().unwrap()).file_name(),
        Some("blink".as_ref())
    );
    insta::assert_snapshot!(serde_json::to_string_pretty(&result(&lines)["data"]).unwrap());
}

#[test]
fn new_and_target_set() {
    let home = tempfile::tempdir().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let (lines, code) = events(
        idf_in(home.path(), dir.path()),
        &["new", "blink", "--target", "esp32s3"],
    );
    assert_eq!(code, 0);
    let data = &result(&lines)["data"];
    assert_eq!(data["name"], "blink");
    assert_eq!(data["target"], "esp32s3");
    assert!(data["path"].as_str().unwrap().ends_with("blink"));
    assert!(
        lines
            .iter()
            .any(|l| l["type"] == "status" && l["verb"] == "Created")
    );

    let root = dir.path().join("blink");
    let (lines, _) = events(idf_in(home.path(), &root), &["target", "set", "esp32c6"]);
    let data = &result(&lines)["data"];
    assert_eq!(data["previous"], "esp32s3");
    assert_eq!(data["target"], "esp32c6");
}

#[test]
fn sdk_list_on_empty_cache() {
    let home = tempfile::tempdir().unwrap();
    let (lines, code) = events(idf_in(home.path(), home.path()), &["sdk", "list"]);
    assert_eq!(code, 0);
    assert_eq!(result(&lines)["data"], serde_json::json!({"sdks": []}));
}

#[test]
fn clean_lists_what_it_removed() {
    let home = tempfile::tempdir().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let root = new_project(home.path(), dir.path(), "blink");
    std::fs::create_dir_all(root.join("build/esp32c3/dev")).unwrap();
    let (lines, _) = events(idf_in(home.path(), &root), &["clean"]);
    let removed = result(&lines)["data"]["removed"]
        .as_array()
        .unwrap()
        .clone();
    assert_eq!(removed.len(), 1);
    assert!(removed[0].as_str().unwrap().ends_with("build/esp32c3/dev"));
}

#[test]
fn idf_toml_errors_point_at_the_line() {
    let home = tempfile::tempdir().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let root = new_project(home.path(), dir.path(), "blink");
    let toml = root.join("idf.toml");
    let mut text = std::fs::read_to_string(&toml).unwrap();
    text.push_str("[bulid]\n");
    std::fs::write(&toml, text).unwrap();
    let (lines, code) = events(idf_in(home.path(), &root), &["target", "list"]);
    assert_eq!(code, 1);
    let error = &result(&lines)["error"];
    assert!(error["file"].as_str().unwrap().ends_with("idf.toml"));
    assert_eq!(error["line"], 5);
    assert_eq!(error["column"], 2);
    assert!(
        error["label"]
            .as_str()
            .unwrap()
            .contains("unknown field `bulid`")
    );
}

#[test]
fn usage_errors_are_one_result_line() {
    let home = tempfile::tempdir().unwrap();
    let (lines, code) = events(idf_in(home.path(), home.path()), &["bulid"]);
    assert_eq!(code, 2);
    assert_eq!(lines.len(), 1);
    let error = &result(&lines)["error"];
    assert!(error["message"].as_str().unwrap().contains("bulid"));
    assert!(!error["help"].as_str().unwrap().is_empty());
}

#[test]
fn interactive_commands_are_refused() {
    let home = tempfile::tempdir().unwrap();
    for (args, command) in [
        (&["monitor"][..], "monitor"),
        (&["config", "menu"][..], "config menu"),
        (&["size"][..], "size"),
    ] {
        let (lines, code) = events(idf_in(home.path(), home.path()), args);
        assert_eq!(code, 2, "{args:?}");
        assert_eq!(lines[0]["command"], command);
        let error = &result(&lines)["error"];
        assert_eq!(
            error["message"],
            format!("`idf {command}` does not support --json")
        );
        assert!(error["help"].is_string(), "{args:?}");
    }
}

#[test]
fn errors_before_connecting_are_results() {
    let home = tempfile::tempdir().unwrap();
    let (lines, code) = events(
        idf_in(home.path(), home.path()),
        &["erase", "--region", "0x9001", "4K"],
    );
    assert_eq!(code, 1);
    assert!(
        result(&lines)["error"]["message"]
            .as_str()
            .unwrap()
            .contains("multiples of 4K")
    );
}

#[test]
fn help_stays_human() {
    Command::cargo_bin("idf")
        .unwrap()
        .args(["--json", "--help"])
        .assert()
        .success()
        .stdout(predicates::str::contains("Usage:"));
}

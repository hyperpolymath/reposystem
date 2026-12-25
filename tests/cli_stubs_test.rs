// SPDX-License-Identifier: MPL-2.0
// SPDX-FileCopyrightText: 2026 Jonathan D.A. Jewell
//! CLI tests for completions, config, --data-dir and export formats/filters

use reposystem::types::GraphStore;
use std::path::Path;
use std::process::{Command, Output};
use tempfile::TempDir;

const GRAPH: &str = r#"{
  "repos": [
    {"kind":"Repo","id":"repo:gh:t/alpha","forge":"gh","owner":"t","name":"alpha","default_branch":"main","visibility":"public","tags":["x"],"imports":{"source":"test","path_hint":null,"imported_at":"2025-01-01T00:00:00Z"},"local_path":null},
    {"kind":"Repo","id":"repo:gh:t/beta","forge":"gh","owner":"t","name":"beta","default_branch":"main","visibility":"public","tags":[],"imports":{"source":"test","path_hint":null,"imported_at":"2025-01-01T00:00:00Z"},"local_path":null},
    {"kind":"Repo","id":"repo:gh:t/gamma","forge":"gh","owner":"t","name":"gamma","default_branch":"main","visibility":"public","tags":[],"imports":{"source":"test","path_hint":null,"imported_at":"2025-01-01T00:00:00Z"},"local_path":null}
  ],
  "groups": [
    {"kind":"Group","id":"group:all","name":"all","description":null,"members":["repo:gh:t/alpha","repo:gh:t/gamma"]},
    {"kind":"Group","id":"group:rest","name":"rest","description":null,"members":["repo:gh:t/gamma"]}
  ]
}"#;

/// Run the binary with HOME isolated in `home` and no inherited settings.
fn run(home: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_reposystem"))
        .env_remove("REPOSYSTEM_DATA_DIR")
        .env_remove("REPOSYSTEM_CONFIG")
        .env_remove("XDG_CONFIG_HOME")
        .env_remove("XDG_DATA_HOME")
        .env("HOME", home)
        .args(args)
        .output()
        .expect("failed to run reposystem")
}

fn ok(home: &Path, args: &[&str]) -> String {
    let out = run(home, args);
    assert!(
        out.status.success(),
        "{args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

fn fails(home: &Path, args: &[&str]) -> String {
    let out = run(home, args);
    assert!(!out.status.success(), "{args:?} should fail");
    String::from_utf8(out.stderr).unwrap()
}

/// A home directory plus a data directory holding `GRAPH`.
fn fixture() -> (TempDir, String) {
    let home = TempDir::new().unwrap();
    let data = home.path().join("data");
    std::fs::create_dir(&data).unwrap();
    std::fs::write(data.join("graph.json"), GRAPH).unwrap();
    let data = data.to_str().unwrap().to_string();
    (home, data)
}

#[test]
fn completions_cover_subcommands_for_every_shell() {
    let home = TempDir::new().unwrap();
    for shell in ["bash", "zsh", "fish", "powershell", "elvish"] {
        let script = ok(home.path(), &["completions", shell]);
        for word in ["reposystem", "weak-links", "export"] {
            assert!(script.contains(word), "{shell} script lacks {word}");
        }
    }
}

#[test]
fn data_dir_flag_is_honoured() {
    let (home, data) = fixture();
    let dot = ok(home.path(), &["--data-dir", &data, "export"]);
    assert!(dot.contains("repo:gh:t/alpha"));
}

#[test]
fn yaml_and_toml_exports_match_json() {
    let (home, data) = fixture();
    let export = |f: &str| ok(home.path(), &["--data-dir", &data, "export", "--format", f]);
    let json: GraphStore = serde_json::from_str(&export("json")).unwrap();
    let yaml: GraphStore = serde_norway::from_str(&export("yaml")).unwrap();
    let toml: GraphStore = toml::from_str(&export("toml")).unwrap();
    let value = |s: &GraphStore| serde_json::to_value(s).unwrap();
    assert_eq!(json.repos.len(), 3);
    assert_eq!(value(&json), value(&yaml));
    assert_eq!(value(&json), value(&toml));
}

#[test]
fn aspect_filter_keeps_annotated_part_only() {
    let (home, data) = fixture();
    let with = |args: &[&str]| ok(home.path(), &[&["--data-dir", &data], args].concat());
    with(&["edge", "add", "--from", "alpha", "--to", "beta"]);
    with(&["edge", "add", "--from", "beta", "--to", "gamma"]);
    for repo in ["alpha", "beta"] {
        with(&[
            "aspect", "tag", "--target", repo, "--aspect", "security", "--reason", "r",
        ]);
    }

    let out = with(&["export", "--format", "json", "--aspect", "security"]);
    let got: GraphStore = serde_json::from_str(&out).unwrap();
    let names: Vec<_> = got.repos.iter().map(|r| r.name.as_str()).collect();
    assert_eq!(names, ["alpha", "beta"]);
    assert_eq!(got.edges.len(), 1);
    assert_eq!(got.edges[0].to, "repo:gh:t/beta");
    assert_eq!(got.groups.len(), 1);
    assert_eq!(got.groups[0].members, ["repo:gh:t/alpha"]);

    // Exporting must not change the stored graph.
    let all: GraphStore = serde_json::from_str(&with(&["export", "--format", "json"])).unwrap();
    assert_eq!((all.repos.len(), all.edges.len()), (3, 2));

    let err = fails(
        home.path(),
        &["--data-dir", &data, "export", "--aspect", "nope"],
    );
    assert!(err.contains("Unknown aspect: nope"), "{err}");
}

#[test]
fn config_round_trips_and_takes_effect() {
    let (home, data) = fixture();
    let h = home.path();
    assert_eq!(ok(h, &["config", "log_level"]).trim(), "info");
    ok(h, &["config", "log_level", "error"]);
    ok(h, &["config", "data_dir", &data]);
    assert_eq!(ok(h, &["config", "log_level"]).trim(), "error");
    assert_eq!(ok(h, &["config", "data_dir"]).trim(), data);

    let out = run(h, &["export"]);
    assert!(String::from_utf8_lossy(&out.stdout).contains("repo:gh:t/alpha"));
    assert!(
        !String::from_utf8_lossy(&out.stderr).contains("INFO"),
        "log_level=error was ignored"
    );

    // The flag beats the config file.
    let other = h.join("other");
    let other = other.to_str().unwrap();
    assert_eq!(
        ok(h, &["--data-dir", other, "config", "data_dir"]).trim(),
        other
    );
}

#[test]
fn config_rejects_bad_input_and_keeps_the_file() {
    let home = TempDir::new().unwrap();
    let h = home.path();
    assert!(fails(h, &["config", "nope"]).contains("Unknown config key"));
    assert!(fails(h, &["config", "log_level", "loud"]).contains("Invalid log_level"));

    let file = h.join("bad.toml");
    std::fs::write(&file, "invalid: toml: :::").unwrap();
    let file_arg = file.to_str().unwrap();
    assert!(
        fails(h, &["--config", file_arg, "config", "log_level", "warn"])
            .contains("Failed to parse config")
    );
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        "invalid: toml: :::"
    );
    assert!(
        fails(h, &["--config", "/nonexistent.toml", "export"]).contains("Config file not found")
    );
}

#[test]
fn config_set_keeps_unrelated_settings() {
    let home = TempDir::new().unwrap();
    let file = home.path().join("c.toml");
    std::fs::write(&file, "[other]\nkey = 1\n").unwrap();
    let f = file.to_str().unwrap();
    ok(home.path(), &["--config", f, "config", "log_level", "warn"]);
    let table: toml::Table = std::fs::read_to_string(&file).unwrap().parse().unwrap();
    assert_eq!(table["other"]["key"].as_integer(), Some(1));
    assert_eq!(table["log_level"].as_str(), Some("warn"));
}

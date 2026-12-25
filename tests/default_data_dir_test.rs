// SPDX-License-Identifier: MPL-2.0
// SPDX-FileCopyrightText: 2026 Jonathan D.A. Jewell
//! Every command must use the same data directory when none is configured

use std::process::Command;
use tempfile::TempDir;

#[test]
fn plan_and_apply_see_what_other_commands_saved() {
    let home = TempDir::new().unwrap();
    let run = |args: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_reposystem"))
            .env_remove("REPOSYSTEM_DATA_DIR")
            .env_remove("REPOSYSTEM_CONFIG")
            .env_remove("XDG_DATA_HOME")
            .env_remove("XDG_CONFIG_HOME")
            .env("HOME", home.path())
            .current_dir(home.path())
            .args(args)
            .output()
            .unwrap();
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success(), "{args:?}: {err}");
        String::from_utf8(out.stdout).unwrap()
    };

    run(&["scenario", "create", "next"]);
    run(&["plan", "create", "p", "--scenario", "next"]);
    assert!(run(&["plan", "list"]).contains("scenario:next"));
    run(&["apply", "apply", "p"]);
    assert!(run(&["apply", "status"]).contains("Success"));
    assert!(!home.path().join(".reposystem").exists());
}

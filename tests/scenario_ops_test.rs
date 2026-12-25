// SPDX-License-Identifier: MPL-2.0
// SPDX-FileCopyrightText: 2026 Jonathan D.A. Jewell
//! CLI tests for scenario operations and `export --scenario`

use reposystem::types::GraphStore;
use std::process::{Command, Output};
use tempfile::TempDir;

struct Yard(TempDir);

impl Yard {
    /// Repos alpha, beta and gamma; an edge alpha -> beta; a group "core".
    fn new() -> Self {
        let dir = TempDir::new().unwrap();
        let repo = |n: &str| {
            serde_json::json!({
                "kind": "Repo", "id": format!("repo:gh:t/{n}"), "forge": "gh", "owner": "t",
                "name": n, "default_branch": "main", "visibility": "public", "tags": [],
                "imports": {"source": "test", "path_hint": null,
                            "imported_at": "2025-01-01T00:00:00Z"},
                "local_path": null
            })
        };
        let graph = serde_json::json!({"repos": [repo("alpha"), repo("beta"), repo("gamma")]});
        std::fs::write(dir.path().join("graph.json"), graph.to_string()).unwrap();
        let yard = Self(dir);
        yard.ok("edge add --from alpha --to beta");
        yard.ok("group create core alpha");
        yard.ok("scenario create next");
        yard
    }

    fn run(&self, args: &str) -> Output {
        Command::new(env!("CARGO_BIN_EXE_reposystem"))
            .env("REPOSYSTEM_DATA_DIR", self.0.path())
            .env("HOME", self.0.path())
            .args(args.split_whitespace())
            .output()
            .unwrap()
    }

    fn ok(&self, args: &str) -> String {
        let out = self.run(args);
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success(), "{args}: {err}");
        String::from_utf8(out.stdout).unwrap()
    }

    fn fails(&self, args: &str, expected: &str) {
        let out = self.run(args);
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(!out.status.success(), "{args} should fail");
        assert!(err.contains(expected), "{args}: {err}");
    }

    /// Edges as "from>to", for the stored graph or under a scenario.
    fn edges(&self, scenario: &str) -> Vec<String> {
        let short = |id: &str| id.rsplit('/').next().unwrap().to_string();
        self.export(scenario)
            .edges
            .iter()
            .map(|e| format!("{}>{}", short(&e.from), short(&e.to)))
            .collect()
    }

    fn export(&self, scenario: &str) -> GraphStore {
        let flag = if scenario.is_empty() {
            String::new()
        } else {
            format!("--scenario {scenario}")
        };
        serde_json::from_str(&self.ok(&format!("export --format json {flag}"))).unwrap()
    }
}

#[test]
fn operations_change_the_scenario_and_not_the_graph() {
    let yard = Yard::new();
    yard.ok("scenario add-op next --op add-edge --from beta --to gamma --rel extends");
    yard.ok("scenario add-op next --op remove-edge --from alpha --to beta");
    yard.ok("scenario add-op next --op set-group --group core --repos beta,gamma");

    assert_eq!(yard.edges("next"), ["beta>gamma"]);
    assert_eq!(yard.edges(""), ["alpha>beta"]);
    assert_eq!(yard.export("next").groups[0].members.len(), 2);
    assert_eq!(yard.export("").groups[0].members.len(), 1);

    let shown = yard.ok("scenario show next");
    assert!(shown.contains("operations (3)"), "{shown}");
    assert!(shown.contains("1. + edge: repo:gh:t/beta"), "{shown}");
}

#[test]
fn removing_an_operation_undoes_it() {
    let yard = Yard::new();
    yard.ok("scenario add-op next --op add-edge --from beta --to gamma");
    yard.ok("scenario add-op next --op remove-edge --from alpha --to beta");
    yard.ok("scenario remove-op next --index 2");
    assert_eq!(yard.edges("next"), ["alpha>beta", "beta>gamma"]);
    yard.fails("scenario remove-op next --index 2", "No operation 2");
    yard.fails("scenario remove-op next --index 0", "No operation 0");
}

#[test]
fn a_scenario_builds_on_its_base() {
    let yard = Yard::new();
    yard.ok("scenario add-op next --op add-edge --from beta --to gamma");
    yard.ok("scenario create later --base next");
    yard.ok("scenario add-op later --op remove-edge --from beta --to gamma");
    assert_eq!(yard.edges("later"), ["alpha>beta"]);
    assert_eq!(yard.edges("next"), ["alpha>beta", "beta>gamma"]);

    // "later" removes the edge that this operation adds.
    yard.fails("scenario remove-op next --index 1", "scenario:later");
    assert_eq!(yard.edges("next"), ["alpha>beta", "beta>gamma"]);
}

#[test]
fn a_stale_scenario_is_reported_and_can_be_repaired() {
    let yard = Yard::new();
    yard.ok("scenario add-op next --op remove-edge --from alpha --to beta");
    yard.ok("edge remove --from alpha --to beta");
    yard.fails("export --scenario next", "Edge not found");

    // It does not block work on other scenarios.
    yard.ok("scenario create other");
    yard.ok("scenario add-op other --op add-edge --from alpha --to gamma");

    yard.ok("scenario remove-op next --index 1");
    assert!(yard.edges("next").is_empty());
}

#[test]
fn bad_operations_are_refused() {
    let yard = Yard::new();
    let add = "scenario add-op next --op";
    yard.fails("scenario add-op next", "--op is required");
    yard.fails(&format!("{add} explode"), "Unknown operation");
    yard.fails(&format!("{add} add-edge --from alpha"), "--from and --to");
    yard.fails(
        &format!("{add} add-edge --from alpha --to beta"),
        "already exists",
    );
    yard.fails(
        &format!("{add} remove-edge --from beta --to gamma"),
        "No edge from",
    );
    yard.fails(
        &format!("{add} remove-edge --edge edge:nope"),
        "would break",
    );
    yard.fails(&format!("{add} set-group --group nope"), "Group not found");
    yard.fails("scenario add-op nope --op add-edge", "Scenario not found");
    yard.fails("export --scenario nope", "Scenario not found");
    yard.fails("scenario compare next --base nope", "Scenario not found");
    assert!(yard.ok("scenario show next").contains("operations (0)"));
}

#[test]
fn compare_lists_the_operations() {
    let yard = Yard::new();
    yard.ok("scenario add-op next --op add-edge --from beta --to gamma");
    let out = yard.ok("scenario compare next");
    assert!(out.contains("+ edge: repo:gh:t/beta"), "{out}");
}

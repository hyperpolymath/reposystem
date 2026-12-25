// SPDX-License-Identifier: MPL-2.0
// SPDX-FileCopyrightText: 2026 Jonathan D.A. Jewell
//! A failed binding operation must leave existing bindings alone

use reposystem::graph::EcosystemGraph;
use serde_json::json;
use std::process::Command;
use tempfile::TempDir;

#[test]
fn failed_operations_keep_the_binding_that_was_there() {
    let binding = json!({
        "kind": "SlotBinding", "id": "binding:1", "consumer_id": "repo:gh:t/a",
        "slot_id": "slot:s", "provider_id": "provider:old", "mode": "manual",
        "created_at": "2025-01-01T00:00:00Z", "created_by": "test"
    });
    let create = json!({
        "op": "create_binding", "consumer_id": "repo:gh:t/a", "slot_id": "slot:s",
        "provider_id": "provider:new", "risk": "low", "reason": "r"
    });
    let switch = json!({
        "op": "switch_binding", "binding_id": "binding:1", "consumer_id": "repo:gh:t/a",
        "slot_id": "slot:s", "from_provider_id": "provider:old",
        "to_provider_id": "provider:missing", "risk": "low", "reason": "r"
    });

    for operation in [create, switch] {
        for flags in [&["--auto-rollback"][..], &[]] {
            let dir = TempDir::new().unwrap();
            let write = |name: &str, value: serde_json::Value| {
                std::fs::write(dir.path().join(name), value.to_string()).unwrap();
            };
            write("slots.json", json!({ "bindings": [binding] }));
            write(
                "plans.json",
                json!({ "plans": [{
                    "kind": "Plan", "id": "plan:p", "name": "p", "scenario_id": "scenario:s",
                    "description": null, "operations": [operation], "overall_risk": "low",
                    "status": "ready", "created_at": "2025-01-01T00:00:00Z",
                    "created_by": "test", "applied_at": null, "rollback_plan_id": null
                }]}),
            );

            let out = Command::new(env!("CARGO_BIN_EXE_reposystem"))
                .env("REPOSYSTEM_DATA_DIR", dir.path())
                .env("HOME", dir.path())
                .args(["apply", "apply", "p"])
                .args(flags)
                .output()
                .unwrap();
            let stdout = String::from_utf8_lossy(&out.stdout);
            assert!(stdout.contains("FAILED"), "{stdout}");

            let graph = EcosystemGraph::load(dir.path()).unwrap();
            let ids: Vec<_> = graph.slots.bindings.iter().map(|b| b.id.as_str()).collect();
            assert_eq!(ids, ["binding:1"], "{operation} {flags:?}\n{stdout}");
        }
    }
}

// SPDX-License-Identifier: MPL-2.0
// SPDX-FileCopyrightText: 2025 Jonathan D.A. Jewell
//
//! Apply and rollback plan execution

use crate::graph::EcosystemGraph;
use crate::types::{
    ApplyResult, AuditEntry, BindingMode, OpResult, Plan, PlanOp, PlanStatus, SlotBinding,
};
use anyhow::{anyhow, bail, Context, Result};
use chrono::Utc;
use std::path::Path;

/// Arguments for apply commands
#[derive(Debug, Default)]
pub struct ApplyArgs {
    /// Dry-run mode - show what would happen without executing
    pub dry_run: bool,
    /// Auto-rollback on failure - revert changes if any operation fails
    pub auto_rollback: bool,
    /// Skip health check after successful apply
    pub skip_health_check: bool,
}

/// Run apply command
///
/// # Errors
/// Returns an error if the action is unknown, the plan does not exist or is not
/// in a state that allows the action, or the graph cannot be loaded or saved.
pub fn run(action: &str, plan_name: Option<&str>, args: &ApplyArgs) -> Result<()> {
    let data_dir = crate::commands::data_dir()?;

    match action {
        "apply" | "execute" => run_apply(&data_dir, plan_name, args),
        "undo" | "rollback" => run_undo(&data_dir, plan_name, args),
        "status" | "audit" | "log" => run_audit_log(&data_dir, plan_name),
        _ => {
            bail!("Unknown apply action: {action}. Use apply, undo, or status");
        }
    }
}

/// Load the graph and find the plan to work on
fn load_plan(data_dir: &Path, plan_name: Option<&str>) -> Result<(EcosystemGraph, Plan)> {
    let plan_id = plan_name.context("Plan name/ID is required")?;
    let graph = EcosystemGraph::load(data_dir).context("Failed to load ecosystem graph")?;
    let plan = graph
        .plans
        .plans
        .iter()
        .find(|p| p.id == plan_id || p.name == plan_id)
        .cloned()
        .ok_or_else(|| anyhow!("Plan not found: {plan_id}"))?;
    Ok((graph, plan))
}

/// Apply a plan
fn run_apply(data_dir: &Path, plan_name: Option<&str>, args: &ApplyArgs) -> Result<()> {
    let (mut graph, plan) = load_plan(data_dir, plan_name)?;

    if plan.status == PlanStatus::Applied {
        return Err(anyhow!("Plan has already been applied"));
    }

    if args.dry_run {
        println!("Dry-run: Would apply plan '{}'", plan.name);
        println!();
        println!("Operations to execute:");
        print_operations(&plan.operations);
        println!();
        println!("Overall risk: {:?}", plan.overall_risk);
        return Ok(());
    }

    println!("Applying plan: {}", plan.name);
    println!("{}", "-".repeat(60));

    let started_at = Utc::now();
    let mut op_results: Vec<OpResult> = Vec::new();
    let mut notes: Vec<String> = Vec::new();
    let mut failure_index: Option<usize> = None;

    // Execute operations
    for (i, op) in plan.operations.iter().enumerate() {
        let op_result = run_operation(&mut graph, op, i, plan.operations.len());
        let success = op_result.success;
        op_results.push(op_result);

        if !success {
            failure_index = Some(i);
            if args.auto_rollback {
                notes.push(format!(
                    "Auto-rollback triggered after operation {} failed",
                    i + 1
                ));
                break;
            }
        }
    }

    let finished_at = Utc::now();

    // Determine result
    let (result, rollback_plan_id) = match failure_index {
        None => (ApplyResult::Success, None),
        Some(_) if !args.auto_rollback => (ApplyResult::PartialFailure, None),
        Some(i) => match execute_rollback(&mut graph, &plan, i) {
            Ok(rollback_id) => (ApplyResult::RolledBack, Some(rollback_id)),
            Err(e) => {
                notes.push(format!("Rollback failed: {e}"));
                (ApplyResult::Failure, None)
            }
        },
    };
    let auto_rollback_triggered = args.auto_rollback && failure_index.is_some();

    // Health check
    let health_check_passed = (!args.skip_health_check && result == ApplyResult::Success)
        .then(|| run_health_check(&graph));
    if health_check_passed == Some(false) {
        notes.push("Health check failed - manual review recommended".into());
    }

    graph.audit.entries.push(AuditEntry {
        kind: "AuditEntry".into(),
        id: format!("audit:{}:{}", plan.id, started_at.timestamp()),
        plan_id: plan.id.clone(),
        result,
        op_results,
        started_at,
        finished_at,
        applied_by: current_user("unknown"),
        auto_rollback_triggered,
        rollback_plan_id: rollback_plan_id.clone(),
        health_check_passed,
        notes,
    });

    // Update plan status
    if let Some(p) = graph.plans.plans.iter_mut().find(|p| p.id == plan.id) {
        if result == ApplyResult::Success {
            p.status = PlanStatus::Applied;
            p.applied_at = Some(Utc::now());
        } else {
            p.status = PlanStatus::Draft;
        }
    }

    // Save changes
    graph.save(data_dir).context("Failed to save graph")?;

    print_apply_summary(result, health_check_passed, rollback_plan_id.as_deref());
    Ok(())
}

fn print_apply_summary(
    result: ApplyResult,
    health_check_passed: Option<bool>,
    rollback_plan_id: Option<&str>,
) {
    println!();
    println!("{}", "=".repeat(60));
    match result {
        ApplyResult::Success => {
            println!("Plan applied successfully!");
            match health_check_passed {
                Some(true) => println!("Health check: PASSED"),
                Some(false) => println!("Health check: FAILED - review recommended"),
                None => {}
            }
        }
        ApplyResult::PartialFailure => {
            println!("Plan partially applied with failures");
            println!("Some operations may need manual cleanup");
        }
        ApplyResult::Failure => {
            println!("Plan application failed");
        }
        ApplyResult::RolledBack => {
            println!("Plan was rolled back due to failure");
            if let Some(rb_id) = rollback_plan_id {
                println!("Rollback plan ID: {rb_id}");
            }
        }
    }
}

/// Undo/rollback a plan
fn run_undo(data_dir: &Path, plan_name: Option<&str>, args: &ApplyArgs) -> Result<()> {
    let (mut graph, plan) = load_plan(data_dir, plan_name)?;

    if plan.status != PlanStatus::Applied {
        return Err(anyhow!("Plan has not been applied, cannot undo"));
    }

    // Generate rollback operations (reverse order)
    let rollback_ops: Vec<PlanOp> = plan
        .operations
        .iter()
        .rev()
        .filter_map(reverse_operation)
        .collect();

    if args.dry_run {
        println!("Dry-run: Would undo plan '{}'", plan.name);
        println!();
        println!("Rollback operations:");
        print_operations(&rollback_ops);
        return Ok(());
    }

    println!("Undoing plan: {}", plan.name);
    println!("{}", "-".repeat(60));

    let started_at = Utc::now();
    let mut op_results: Vec<OpResult> = Vec::new();
    for (i, op) in rollback_ops.iter().enumerate() {
        op_results.push(run_operation(&mut graph, op, i, rollback_ops.len()));
    }
    let failed = op_results.iter().any(|r| !r.success);

    // Create audit entry for the undo
    graph.audit.entries.push(AuditEntry {
        kind: "AuditEntry".into(),
        id: format!("audit:undo:{}:{}", plan.id, started_at.timestamp()),
        plan_id: plan.id.clone(),
        result: if failed {
            ApplyResult::PartialFailure
        } else {
            ApplyResult::Success
        },
        op_results,
        started_at,
        finished_at: Utc::now(),
        applied_by: current_user("unknown"),
        auto_rollback_triggered: false,
        rollback_plan_id: None,
        health_check_passed: None,
        notes: vec!["Manual undo operation".into()],
    });

    // Update plan status back to draft
    if !failed {
        if let Some(p) = graph.plans.plans.iter_mut().find(|p| p.id == plan.id) {
            p.status = PlanStatus::Draft;
            p.applied_at = None;
        }
    }

    graph.save(data_dir).context("Failed to save graph")?;

    println!();
    println!("{}", "=".repeat(60));
    if failed {
        println!("Undo completed with some failures - manual review needed");
    } else {
        println!("Plan undone successfully!");
    }

    Ok(())
}

fn print_operations(ops: &[PlanOp]) {
    for (i, op) in ops.iter().enumerate() {
        println!("  {}. {}", i + 1, op.description());
    }
}

/// Execute one operation of a run, and report how it went
fn run_operation(
    graph: &mut EcosystemGraph,
    op: &PlanOp,
    op_index: usize,
    op_count: usize,
) -> OpResult {
    println!("  [{}/{}] {}", op_index + 1, op_count, op.description());

    let error = execute_operation(graph, op).err().map(|e| e.to_string());
    match &error {
        None => println!("       OK"),
        Some(e) => println!("       FAILED: {e}"),
    }

    OpResult {
        op_index,
        success: error.is_none(),
        error,
        executed_at: Utc::now(),
    }
}

/// The user running the command, for the records it leaves
fn current_user(default: &str) -> String {
    std::env::var("USER").unwrap_or_else(|_| default.into())
}

/// Show audit log
fn run_audit_log(data_dir: &Path, plan_name: Option<&str>) -> Result<()> {
    let graph = EcosystemGraph::load(data_dir).context("Failed to load ecosystem graph")?;

    let entries: Vec<_> = if let Some(plan_id) = plan_name {
        graph
            .audit
            .entries
            .iter()
            .filter(|e| e.plan_id.contains(plan_id))
            .collect()
    } else {
        graph.audit.entries.iter().collect()
    };

    if entries.is_empty() {
        println!("No audit log entries found");
        return Ok(());
    }

    println!("Audit Log ({} entries)", entries.len());
    println!("{}", "=".repeat(80));

    for entry in entries {
        println!();
        println!("ID: {}", entry.id);
        println!("Plan: {}", entry.plan_id);
        println!("Result: {:?}", entry.result);
        println!("Applied by: {}", entry.applied_by);
        println!("Started: {}", entry.started_at.format("%Y-%m-%d %H:%M:%S"));
        println!(
            "Finished: {}",
            entry.finished_at.format("%Y-%m-%d %H:%M:%S")
        );
        println!(
            "Duration: {}ms",
            (entry.finished_at - entry.started_at).num_milliseconds()
        );

        let success_count = entry.op_results.iter().filter(|r| r.success).count();
        let fail_count = entry.op_results.len() - success_count;
        println!("Operations: {success_count} succeeded, {fail_count} failed");

        if entry.auto_rollback_triggered {
            println!("Auto-rollback: triggered");
            if let Some(ref rb_id) = entry.rollback_plan_id {
                println!("Rollback plan: {rb_id}");
            }
        }

        if let Some(health) = entry.health_check_passed {
            println!("Health check: {}", if health { "PASSED" } else { "FAILED" });
        }

        if !entry.notes.is_empty() {
            println!("Notes:");
            for note in &entry.notes {
                println!("  - {note}");
            }
        }

        println!("{}", "-".repeat(80));
    }

    Ok(())
}

/// Execute a single operation. If it fails, the bindings are left as they were.
fn execute_operation(graph: &mut EcosystemGraph, op: &PlanOp) -> Result<()> {
    let bindings = graph.slots.bindings.clone();
    let result = try_operation(graph, op);
    if result.is_err() {
        graph.slots.bindings = bindings;
    }
    result
}

fn try_operation(graph: &mut EcosystemGraph, op: &PlanOp) -> Result<()> {
    match op {
        PlanOp::SwitchBinding {
            binding_id,
            consumer_id,
            slot_id,
            to_provider_id,
            ..
        } => {
            remove_binding(graph, binding_id, slot_id, consumer_id);
            check_provider(graph, slot_id, to_provider_id)?;
            let binding = new_binding(slot_id, consumer_id, to_provider_id);
            graph.slots.bindings.push(binding);
            Ok(())
        }
        PlanOp::CreateBinding {
            consumer_id,
            slot_id,
            provider_id,
            ..
        } => {
            // Check if binding already exists
            if graph
                .slots
                .bindings
                .iter()
                .any(|b| b.slot_id == *slot_id && b.consumer_id == *consumer_id)
            {
                return Err(anyhow!("Binding already exists for this slot/consumer"));
            }

            let binding = new_binding(slot_id, consumer_id, provider_id);
            graph.slots.bindings.push(binding);
            Ok(())
        }
        PlanOp::RemoveBinding {
            binding_id,
            consumer_id,
            slot_id,
            ..
        } => {
            if !remove_binding(graph, binding_id, slot_id, consumer_id) {
                return Err(anyhow!("Binding not found"));
            }
            Ok(())
        }
        PlanOp::GraphChange { change, undo, .. } => graph.apply_planned(change, undo),
        PlanOp::FileChange {
            repo_id,
            file_path,
            change_type,
            ..
        } => {
            // File changes are recorded but not executed automatically
            // This is a safety measure - actual file operations should be done manually
            println!("       [FILE] {change_type:?} {file_path} in {repo_id}");
            println!("       Note: File changes require manual execution");
            Ok(())
        }
    }
}

/// Remove a binding by its ID or, if no binding has that ID, by its slot and
/// consumer. Returns whether anything was removed.
fn remove_binding(
    graph: &mut EcosystemGraph,
    binding_id: &str,
    slot_id: &str,
    consumer_id: &str,
) -> bool {
    let bindings = &mut graph.slots.bindings;
    let initial_len = bindings.len();

    bindings.retain(|b| b.id != binding_id);
    if bindings.len() == initial_len {
        bindings.retain(|b| !(b.slot_id == slot_id && b.consumer_id == consumer_id));
    }
    bindings.len() < initial_len
}

/// Check that a provider exists and meets the slot's version and capabilities
fn check_provider(graph: &EcosystemGraph, slot_id: &str, provider_id: &str) -> Result<()> {
    let provider = graph
        .slots
        .providers
        .iter()
        .find(|p| p.id == provider_id)
        .ok_or_else(|| anyhow!("Provider not found: {provider_id}"))?;
    let slot = graph
        .slots
        .slots
        .iter()
        .find(|s| s.id == slot_id)
        .ok_or_else(|| anyhow!("Slot not found: {slot_id}"))?;

    if slot.interface_version != provider.interface_version {
        return Err(anyhow!(
            "Version mismatch: slot requires {:?}, provider has {:?}",
            slot.interface_version,
            provider.interface_version
        ));
    }

    let mut required = slot.required_capabilities.iter();
    if let Some(cap) = required.find(|cap| !provider.capabilities.contains(cap)) {
        return Err(anyhow!(
            "Missing capability: provider lacks required '{cap}'"
        ));
    }
    Ok(())
}

fn new_binding(slot_id: &str, consumer_id: &str, provider_id: &str) -> SlotBinding {
    SlotBinding {
        kind: "SlotBinding".into(),
        id: binding_id(slot_id, consumer_id, provider_id),
        slot_id: slot_id.into(),
        consumer_id: consumer_id.into(),
        provider_id: provider_id.into(),
        mode: BindingMode::Manual,
        created_at: Utc::now(),
        created_by: current_user("apply"),
    }
}

/// The ID that a binding made by a plan gets
fn binding_id(slot_id: &str, consumer_id: &str, provider_id: &str) -> String {
    let last = |id: &str| id.split(':').next_back().unwrap_or_default().to_string();
    format!(
        "binding:{}:{}:{}",
        last(slot_id),
        last(consumer_id),
        last(provider_id)
    )
}

/// Generate a reverse operation for rollback
fn reverse_operation(op: &PlanOp) -> Option<PlanOp> {
    match op {
        PlanOp::SwitchBinding {
            binding_id,
            consumer_id,
            slot_id,
            from_provider_id,
            to_provider_id,
            risk,
            reason,
        } => Some(PlanOp::SwitchBinding {
            binding_id: binding_id.clone(),
            consumer_id: consumer_id.clone(),
            slot_id: slot_id.clone(),
            from_provider_id: to_provider_id.clone(), // Swap
            to_provider_id: from_provider_id.clone(), // Swap
            risk: *risk,
            reason: format!("Rollback: {reason}"),
        }),
        PlanOp::CreateBinding {
            consumer_id,
            slot_id,
            provider_id,
            risk,
            reason,
        } => Some(PlanOp::RemoveBinding {
            binding_id: binding_id(slot_id, consumer_id, provider_id),
            consumer_id: consumer_id.clone(),
            slot_id: slot_id.clone(),
            provider_id: provider_id.clone(),
            risk: *risk,
            reason: format!("Rollback: {reason}"),
        }),
        PlanOp::RemoveBinding {
            binding_id: _,
            consumer_id,
            slot_id,
            provider_id,
            risk,
            reason,
        } => Some(PlanOp::CreateBinding {
            consumer_id: consumer_id.clone(),
            slot_id: slot_id.clone(),
            provider_id: provider_id.clone(),
            risk: *risk,
            reason: format!("Rollback: {reason}"),
        }),
        PlanOp::GraphChange {
            change,
            undo,
            risk,
            reason,
        } => Some(PlanOp::GraphChange {
            change: undo.clone(),
            undo: change.clone(),
            risk: *risk,
            reason: format!("Rollback: {reason}"),
        }),
        PlanOp::FileChange { .. } => {
            // File changes can't be automatically reversed
            None
        }
    }
}

/// Undo the operations before the one that failed, which changed nothing itself
fn execute_rollback(
    graph: &mut EcosystemGraph,
    plan: &Plan,
    failed_index: usize,
) -> Result<String> {
    let rollback_ops: Vec<PlanOp> = plan.operations[..failed_index]
        .iter()
        .rev()
        .filter_map(reverse_operation)
        .collect();

    let rollback_id = format!("rollback:{}:{}", plan.id, Utc::now().timestamp());

    println!();
    println!("  Executing automatic rollback...");

    for (i, op) in rollback_ops.iter().enumerate() {
        println!(
            "  [rollback {}/{}] {}",
            i + 1,
            rollback_ops.len(),
            op.description()
        );
        if let Err(e) = execute_operation(graph, op) {
            println!("       ROLLBACK FAILED: {e}");
            return Err(anyhow!("Rollback failed at step {}: {}", i + 1, e));
        }
        println!("       OK");
    }

    Ok(rollback_id)
}

/// Run health check after apply
fn run_health_check(graph: &EcosystemGraph) -> bool {
    // Basic health checks:
    // 1. All bindings reference valid slots, consumers, and providers
    // 2. No orphaned providers
    // 3. Slot versions match

    let mut healthy = true;

    for binding in &graph.slots.bindings {
        // Check slot exists
        if !graph.slots.slots.iter().any(|s| s.id == binding.slot_id) {
            eprintln!(
                "Health check: Binding {} references missing slot {}",
                binding.id, binding.slot_id
            );
            healthy = false;
        }
        // Check provider exists
        if !graph
            .slots
            .providers
            .iter()
            .any(|p| p.id == binding.provider_id)
        {
            eprintln!(
                "Health check: Binding {} references missing provider {}",
                binding.id, binding.provider_id
            );
            healthy = false;
        }
    }

    // Check for version mismatches in active bindings
    for binding in &graph.slots.bindings {
        if let (Some(slot), Some(provider)) = (
            graph.slots.slots.iter().find(|s| s.id == binding.slot_id),
            graph
                .slots
                .providers
                .iter()
                .find(|p| p.id == binding.provider_id),
        ) {
            if slot.interface_version != provider.interface_version {
                eprintln!(
                    "Health check: Version mismatch in binding {} (slot: {:?}, provider: {:?})",
                    binding.id, slot.interface_version, provider.interface_version
                );
                healthy = false;
            }
        }
    }

    healthy
}

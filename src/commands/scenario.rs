// SPDX-License-Identifier: MPL-2.0
// SPDX-FileCopyrightText: 2025 Jonathan D.A. Jewell
//! Scenario management commands - create, compare, and switch between scenarios

use super::aspect::{build_annotation, resolve_target, AspectArgs};
use super::edge::{build_edge, resolve_repo_id, EdgeSpec};
use super::{load_graph, slug};
use crate::graph::EcosystemGraph;
use crate::types::{ChangeOp, ChangeSet, Scenario};
use anyhow::{anyhow, bail, Context, Result};
use chrono::Utc;
use std::path::Path;

/// The operation that `add-op` and `remove-op` work on
#[derive(Default)]
pub struct OpArgs {
    /// Operation type: add-edge, remove-edge, set-group, add-annotation or
    /// remove-annotation
    pub op: Option<String>,
    /// Source repository of an edge
    pub from: Option<String>,
    /// Target repository of an edge
    pub to: Option<String>,
    /// Relation type of a new edge
    pub rel: Option<String>,
    /// Channel of a new edge
    pub channel: Option<String>,
    /// Label of a new edge
    pub label: Option<String>,
    /// Edge ID to remove, instead of `from` and `to`
    pub edge: Option<String>,
    /// Group name or ID for set-group
    pub group: Option<String>,
    /// Members for set-group
    pub repos: Vec<String>,
    /// Repo or edge that an annotation is on
    pub target: Option<String>,
    /// Aspect of an annotation
    pub aspect: Option<String>,
    /// Weight of a new annotation (0-3)
    pub weight: Option<u8>,
    /// Polarity of a new annotation
    pub polarity: Option<String>,
    /// Reason for a new annotation
    pub reason: Option<String>,
    /// Number of the operation to remove, as `show` prints it
    pub index: Option<usize>,
}

/// Run scenario command
///
/// # Errors
/// Returns an error if the action or its arguments are not valid, or if the
/// graph cannot be loaded or saved.
pub fn run(action: &str, name: Option<&str>, base: Option<&str>, args: &OpArgs) -> Result<()> {
    let (data_dir, mut graph) = load_graph()?;
    let required_name = || name.context("Scenario name is required");

    match action {
        "create" | "new" => create(&mut graph, &data_dir, required_name()?, base),
        "delete" | "rm" => delete(&mut graph, &data_dir, required_name()?),
        "list" | "ls" => {
            list(&graph);
            Ok(())
        }
        "show" => show(&graph, required_name()?),
        "compare" => {
            let name = name.context("Scenario name is required for compare")?;
            compare(&graph, name, base)
        }
        "add-op" => add_op(&mut graph, &data_dir, required_name()?, args),
        "remove-op" => remove_op(&mut graph, &data_dir, required_name()?, args),
        other => bail!(
            "Unknown action: {other}. Valid: create, delete, list, show, compare, add-op, remove-op"
        ),
    }
}

fn create(
    graph: &mut EcosystemGraph,
    data_dir: &Path,
    name: &str,
    base: Option<&str>,
) -> Result<()> {
    let id = scenario_id(name);

    // Check if scenario already exists
    if scenario_exists(graph, &id) {
        bail!("Scenario already exists: {name}");
    }

    // Validate base scenario if provided
    let base_id = base.map(scenario_id);
    if let (Some(base), Some(base_id)) = (base, &base_id) {
        if !scenario_exists(graph, base_id) {
            bail!("Base scenario not found: {base}");
        }
    }

    graph.store.scenarios.push(Scenario {
        kind: "Scenario".into(),
        id: id.clone(),
        name: name.into(),
        base: base_id,
        description: None,
        created_at: Utc::now(),
    });
    // Create empty changeset for this scenario
    graph.store.changesets.push(ChangeSet {
        kind: "ChangeSet".into(),
        scenario_id: id.clone(),
        ops: vec![],
    });
    graph.save(data_dir)?;

    println!("Created scenario: {name} ({id})");
    if let Some(base) = base {
        println!("  base: {base}");
    }
    Ok(())
}

fn delete(graph: &mut EcosystemGraph, data_dir: &Path, name: &str) -> Result<()> {
    let id = scenario_id(name);

    // Check if any scenarios use this as a base
    let dependents: Vec<_> = graph
        .store
        .scenarios
        .iter()
        .filter(|s| s.base.as_ref() == Some(&id))
        .map(|s| s.name.clone())
        .collect();

    if !dependents.is_empty() {
        bail!("Cannot delete scenario '{name}': used as base by: {dependents:?}");
    }

    let before = graph.store.scenarios.len();
    graph
        .store
        .scenarios
        .retain(|s| s.id != id && s.name != name);
    graph.store.changesets.retain(|c| c.scenario_id != id);

    if graph.store.scenarios.len() < before {
        graph.save(data_dir)?;
        println!("Deleted scenario: {name}");
    } else {
        println!("Scenario not found: {name}");
    }
    Ok(())
}

fn list(graph: &EcosystemGraph) {
    if graph.store.scenarios.is_empty() {
        println!("No scenarios defined. Use 'reposystem scenario create <name>' to create one.");
        return;
    }

    println!("Scenarios ({}):", graph.store.scenarios.len());
    for scenario in &graph.store.scenarios {
        let base_info = scenario
            .base
            .as_ref()
            .map(|b| format!(" (base: {})", b.replace("scenario:", "")))
            .unwrap_or_default();

        println!(
            "  {}{} - {} ops",
            scenario.name,
            base_info,
            operations(graph, &scenario.id).len()
        );
    }
}

fn show(graph: &EcosystemGraph, name: &str) -> Result<()> {
    let scenario = find_by_name(graph, name)?;

    println!("Scenario: {}", scenario.name);
    println!("  id: {}", scenario.id);
    if let Some(base) = &scenario.base {
        println!("  base: {base}");
    }
    if let Some(desc) = &scenario.description {
        println!("  description: {desc}");
    }
    println!(
        "  created: {}",
        scenario.created_at.format("%Y-%m-%d %H:%M:%S")
    );

    if let Some(changeset) = find_changeset(graph, &scenario.id) {
        println!("  operations ({}):", changeset.ops.len());
        for (i, op) in changeset.ops.iter().enumerate() {
            println!("    {}. {}", i + 1, op.description());
        }
    }
    Ok(())
}

/// Compare a scenario with another one, or with the baseline
fn compare(graph: &EcosystemGraph, name: &str, other: Option<&str>) -> Result<()> {
    let scenario = find_by_name(graph, name)?;
    let ops = operations(graph, &scenario.id);

    let (other_name, other_ops) = match other {
        None => ("baseline".to_string(), &[][..]),
        Some(other) => {
            let (other, id) = (slug(other), scenario_id(other));
            if !scenario_exists(graph, &id) {
                bail!("Scenario not found: {other}");
            }
            (other, operations(graph, &id))
        }
    };

    println!("Comparing scenarios:");
    println!("  A: {name} ({} ops)", ops.len());
    println!("  B: {other_name} ({} ops)", other_ops.len());
    println!();

    if ops.is_empty() && other_ops.is_empty() {
        println!("Both scenarios have no operations (same as baseline).");
        return Ok(());
    }
    for (side, ops) in [("A", ops), ("B", other_ops)] {
        println!("Operations in {side} but not in baseline: {}", ops.len());
        for op in ops {
            println!("  {}", op.description());
        }
    }
    Ok(())
}

fn add_op(graph: &mut EcosystemGraph, data_dir: &Path, name: &str, args: &OpArgs) -> Result<()> {
    let id = graph.find_scenario(name)?.id.clone();
    // Resolve names against the graph as this scenario already leaves it.
    let op = build_op(&graph.with_scenario(&id)?, args)?;
    let line = op.description();

    changeset_mut(graph, &id).ops.push(op);
    graph.save(data_dir)?;
    println!("Added to {id}: {line}");
    Ok(())
}

fn remove_op(graph: &mut EcosystemGraph, data_dir: &Path, name: &str, args: &OpArgs) -> Result<()> {
    let id = graph.find_scenario(name)?.id.clone();
    let index = args
        .index
        .context("--index is required (see scenario show)")?;

    let ops = &mut changeset_mut(graph, &id).ops;
    if index == 0 || index > ops.len() {
        bail!("No operation {} in {} ({} ops)", index, id, ops.len());
    }
    let op = ops.remove(index - 1);
    graph.save(data_dir)?;
    println!("Removed from {}: {}", id, op.description());
    Ok(())
}

fn scenario_id(name: &str) -> String {
    format!("scenario:{}", slug(name))
}

fn scenario_exists(graph: &EcosystemGraph, id: &str) -> bool {
    graph.store.scenarios.iter().any(|s| s.id == id)
}

fn find_by_name<'a>(graph: &'a EcosystemGraph, name: &str) -> Result<&'a Scenario> {
    let id = scenario_id(name);
    graph
        .store
        .scenarios
        .iter()
        .find(|s| s.id == id || s.name == name)
        .ok_or_else(|| anyhow!("Scenario not found: {name}"))
}

fn find_changeset<'a>(graph: &'a EcosystemGraph, scenario_id: &str) -> Option<&'a ChangeSet> {
    let mut changesets = graph.store.changesets.iter();
    changesets.find(|c| c.scenario_id == scenario_id)
}

/// The operations of a scenario; none if it has no changeset
fn operations<'a>(graph: &'a EcosystemGraph, scenario_id: &str) -> &'a [ChangeOp] {
    find_changeset(graph, scenario_id).map_or(&[], |c| c.ops.as_slice())
}

/// Build the operation described by `args`
fn build_op(graph: &EcosystemGraph, args: &OpArgs) -> Result<ChangeOp> {
    const VALID: &str = "add-edge, remove-edge, set-group, add-annotation";
    match args.op.as_deref() {
        Some("add-edge") => {
            let (from, to) = args.endpoints()?;
            let edge = build_edge(
                graph,
                EdgeSpec {
                    from,
                    to,
                    rel: args.rel.as_deref(),
                    channel: args.channel.as_deref(),
                    label: args.label.as_deref(),
                    evidence: None,
                },
            )?;
            if graph.edges().iter().any(|e| e.id == edge.id) {
                bail!("Edge already exists: {}", edge.id);
            }
            Ok(ChangeOp::AddEdge { edge })
        }
        Some("remove-edge") => Ok(ChangeOp::RemoveEdge {
            edge_id: find_edge_id(graph, args)?,
        }),
        Some("set-group") => {
            let group = args.group.as_deref().context("--group is required")?;
            let group_id = graph
                .groups()
                .iter()
                .find(|g| g.id == group || g.name == group)
                .map(|g| g.id.clone())
                .ok_or_else(|| anyhow!("Group not found: {group}"))?;
            let members = args
                .repos
                .iter()
                .map(|r| resolve_repo_id(graph, r))
                .collect::<Result<_>>()?;
            Ok(ChangeOp::SetGroupMembership { group_id, members })
        }
        Some("add-annotation") => {
            let (target, aspect) = args.annotated()?;
            let annotation = build_annotation(
                graph,
                target,
                aspect,
                AspectArgs {
                    weight: args.weight,
                    polarity: args.polarity.clone(),
                    reason: args.reason.clone(),
                    evidence: None,
                },
            )?;
            Ok(ChangeOp::AddAnnotation { annotation })
        }
        Some("remove-annotation") => {
            let (target, aspect) = args.annotated()?;
            let target = resolve_target(graph, target)?;
            let aspect_id = graph.resolve_aspect(aspect)?;
            let mut annotations = graph.aspects.annotations.iter();
            let annotation = annotations
                .find(|a| a.target == target && a.aspect_id == aspect_id)
                .ok_or_else(|| anyhow!("No {aspect} annotation on {target}"))?;
            Ok(ChangeOp::RemoveAnnotation {
                annotation_id: annotation.id.clone(),
            })
        }
        Some(other) => bail!("Unknown operation: {other}. Valid: {VALID}, remove-annotation"),
        None => bail!("--op is required: {VALID} or remove-annotation"),
    }
}

/// The edge to remove, given as `--edge` or as `--from` and `--to`
fn find_edge_id(graph: &EcosystemGraph, args: &OpArgs) -> Result<String> {
    if let Some(id) = &args.edge {
        if !graph.edges().iter().any(|e| e.id == *id) {
            bail!("Edge not found: {id}");
        }
        return Ok(id.clone());
    }
    let (from, to) = args.endpoints()?;
    let (from, to) = (resolve_repo_id(graph, from)?, resolve_repo_id(graph, to)?);
    let ids: Vec<_> = graph
        .edges()
        .iter()
        .filter(|e| e.from == from && e.to == to)
        .map(|e| e.id.clone())
        .collect();
    match ids.as_slice() {
        [] => bail!("No edge from {from} to {to}"),
        [id] => Ok(id.clone()),
        _ => bail!("Several edges match; choose one with --edge: {ids:?}"),
    }
}

impl OpArgs {
    fn endpoints(&self) -> Result<(&str, &str)> {
        self.from
            .as_deref()
            .zip(self.to.as_deref())
            .context("--from and --to are required")
    }

    fn annotated(&self) -> Result<(&str, &str)> {
        self.target
            .as_deref()
            .zip(self.aspect.as_deref())
            .context("--target and --aspect are required")
    }
}

/// The changeset of a scenario, created if missing
fn changeset_mut<'a>(graph: &'a mut EcosystemGraph, scenario_id: &str) -> &'a mut ChangeSet {
    let changesets = &mut graph.store.changesets;
    let i = changesets
        .iter()
        .position(|c| c.scenario_id == scenario_id)
        .unwrap_or_else(|| {
            changesets.push(ChangeSet {
                kind: "ChangeSet".into(),
                scenario_id: scenario_id.into(),
                ops: vec![],
            });
            changesets.len() - 1
        });
    &mut changesets[i]
}

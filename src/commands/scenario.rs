// SPDX-License-Identifier: MPL-2.0
// SPDX-FileCopyrightText: 2025 Jonathan D.A. Jewell
//! Scenario management commands - create, compare, and switch between scenarios

use super::aspect::{build_annotation, resolve_target, AspectArgs};
use super::edge::{build_edge, resolve_repo_id, EdgeSpec};
use crate::graph::EcosystemGraph;
use crate::types::{ChangeOp, ChangeSet, Scenario};
use anyhow::{Context, Result};
use chrono::Utc;
use std::path::PathBuf;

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
pub fn run(action: &str, name: Option<String>, base: Option<String>, args: OpArgs) -> Result<()> {
    let data_dir = get_data_dir()?;
    let mut graph = EcosystemGraph::load(&data_dir)
        .with_context(|| format!("Failed to load graph from {}", data_dir.display()))?;

    match action {
        "create" | "new" => {
            let name = name.ok_or_else(|| anyhow::anyhow!("Scenario name is required"))?;
            let scenario_id = format!("scenario:{}", slug(&name));

            // Check if scenario already exists
            if graph.store.scenarios.iter().any(|s| s.id == scenario_id) {
                anyhow::bail!("Scenario already exists: {}", name);
            }

            // Validate base scenario if provided
            if let Some(ref base_name) = base {
                let base_id = format!("scenario:{}", slug(base_name));
                if !graph.store.scenarios.iter().any(|s| s.id == base_id) {
                    anyhow::bail!("Base scenario not found: {}", base_name);
                }
            }

            let base_id = base.as_ref().map(|b| format!("scenario:{}", slug(b)));

            let scenario = Scenario {
                kind: "Scenario".into(),
                id: scenario_id.clone(),
                name: name.to_string(),
                base: base_id,
                description: None,
                created_at: Utc::now(),
            };

            // Create empty changeset for this scenario
            let changeset = ChangeSet {
                kind: "ChangeSet".into(),
                scenario_id: scenario_id.clone(),
                ops: vec![],
            };

            graph.store.scenarios.push(scenario);
            graph.store.changesets.push(changeset);
            graph.save(&data_dir)?;

            println!("Created scenario: {} ({})", name, scenario_id);
            if let Some(b) = base {
                println!("  base: {}", b);
            }
        }

        "delete" | "rm" => {
            let name = name.ok_or_else(|| anyhow::anyhow!("Scenario name is required"))?;
            let scenario_id = format!("scenario:{}", slug(&name));

            // Check if any scenarios use this as a base
            let dependents: Vec<_> = graph
                .store
                .scenarios
                .iter()
                .filter(|s| s.base.as_ref() == Some(&scenario_id))
                .map(|s| s.name.clone())
                .collect();

            if !dependents.is_empty() {
                anyhow::bail!(
                    "Cannot delete scenario '{}': used as base by: {:?}",
                    name,
                    dependents
                );
            }

            let before = graph.store.scenarios.len();
            graph
                .store
                .scenarios
                .retain(|s| s.id != scenario_id && s.name != name);
            graph
                .store
                .changesets
                .retain(|c| c.scenario_id != scenario_id);

            if graph.store.scenarios.len() < before {
                graph.save(&data_dir)?;
                println!("Deleted scenario: {}", name);
            } else {
                println!("Scenario not found: {}", name);
            }
        }

        "list" | "ls" => {
            if graph.store.scenarios.is_empty() {
                println!(
                    "No scenarios defined. Use 'reposystem scenario create <name>' to create one."
                );
                return Ok(());
            }

            println!("Scenarios ({}):", graph.store.scenarios.len());
            for scenario in &graph.store.scenarios {
                let ops_count = graph
                    .store
                    .changesets
                    .iter()
                    .find(|c| c.scenario_id == scenario.id)
                    .map(|c| c.ops.len())
                    .unwrap_or(0);

                let base_info = scenario
                    .base
                    .as_ref()
                    .map(|b| format!(" (base: {})", b.replace("scenario:", "")))
                    .unwrap_or_default();

                println!("  {}{} - {} ops", scenario.name, base_info, ops_count);
            }
        }

        "show" => {
            let name = name.ok_or_else(|| anyhow::anyhow!("Scenario name is required"))?;
            let scenario_id = format!("scenario:{}", slug(&name));

            let scenario = graph
                .store
                .scenarios
                .iter()
                .find(|s| s.id == scenario_id || s.name == name)
                .ok_or_else(|| anyhow::anyhow!("Scenario not found: {}", name))?;

            let changeset = graph
                .store
                .changesets
                .iter()
                .find(|c| c.scenario_id == scenario.id);

            println!("Scenario: {}", scenario.name);
            println!("  id: {}", scenario.id);
            if let Some(base) = &scenario.base {
                println!("  base: {}", base);
            }
            if let Some(desc) = &scenario.description {
                println!("  description: {}", desc);
            }
            println!(
                "  created: {}",
                scenario.created_at.format("%Y-%m-%d %H:%M:%S")
            );

            if let Some(cs) = changeset {
                println!("  operations ({}):", cs.ops.len());
                for (i, op) in cs.ops.iter().enumerate() {
                    println!("    {}. {}", i + 1, op.description());
                }
            }
        }

        "compare" => {
            // Compare two scenarios (name is scenario A, base is scenario B)
            let name =
                name.ok_or_else(|| anyhow::anyhow!("Scenario name is required for compare"))?;
            let scenario_a_id = format!("scenario:{}", slug(&name));
            let scenario_b_id = base
                .map(|b| format!("scenario:{}", slug(&b)))
                .unwrap_or_else(|| "baseline".into());

            let scenario_a = graph
                .store
                .scenarios
                .iter()
                .find(|s| s.id == scenario_a_id || s.name == name);

            if scenario_a.is_none() {
                anyhow::bail!("Scenario not found: {}", name);
            }
            if scenario_b_id != "baseline"
                && !graph.store.scenarios.iter().any(|s| s.id == scenario_b_id)
            {
                anyhow::bail!(
                    "Scenario not found: {}",
                    scenario_b_id.replace("scenario:", "")
                );
            }

            let changeset_a = scenario_a.and_then(|s| {
                graph
                    .store
                    .changesets
                    .iter()
                    .find(|c| c.scenario_id == s.id)
            });

            let changeset_b = if scenario_b_id == "baseline" {
                None
            } else {
                graph
                    .store
                    .scenarios
                    .iter()
                    .find(|s| s.id == scenario_b_id)
                    .and_then(|s| {
                        graph
                            .store
                            .changesets
                            .iter()
                            .find(|c| c.scenario_id == s.id)
                    })
            };

            let ops_a = changeset_a.map(|c| c.ops.len()).unwrap_or(0);
            let ops_b = changeset_b.map(|c| c.ops.len()).unwrap_or(0);

            println!("Comparing scenarios:");
            println!("  A: {} ({} ops)", name, ops_a);
            println!(
                "  B: {} ({} ops)",
                scenario_b_id.replace("scenario:", ""),
                ops_b
            );
            println!();

            if ops_a == 0 && ops_b == 0 {
                println!("Both scenarios have no operations (same as baseline).");
            } else {
                for (side, changeset) in [("A", changeset_a), ("B", changeset_b)] {
                    let ops = changeset.map(|c| c.ops.as_slice()).unwrap_or_default();
                    println!("Operations in {} but not in baseline: {}", side, ops.len());
                    for op in ops {
                        println!("  {}", op.description());
                    }
                }
            }
        }

        "add-op" => {
            let name = name.ok_or_else(|| anyhow::anyhow!("Scenario name is required"))?;
            let id = graph.find_scenario(&name)?.id.clone();
            // Resolve names against the graph as this scenario already leaves it.
            let op = build_op(&graph.with_scenario(&id)?, &args)?;
            let line = op.description();

            let before = broken(&graph);
            changeset_mut(&mut graph, &id).ops.push(op);
            check_none_broken(&graph, &before)?;
            graph.save(&data_dir)?;
            println!("Added to {}: {}", id, line);
        }

        "remove-op" => {
            let name = name.ok_or_else(|| anyhow::anyhow!("Scenario name is required"))?;
            let id = graph.find_scenario(&name)?.id.clone();
            let index = args
                .index
                .ok_or_else(|| anyhow::anyhow!("--index is required (see scenario show)"))?;

            let before = broken(&graph);
            let ops = &mut changeset_mut(&mut graph, &id).ops;
            if index == 0 || index > ops.len() {
                anyhow::bail!("No operation {} in {} ({} ops)", index, id, ops.len());
            }
            let op = ops.remove(index - 1);
            check_none_broken(&graph, &before)?;
            graph.save(&data_dir)?;
            println!("Removed from {}: {}", id, op.description());
        }

        other => {
            anyhow::bail!(
                "Unknown action: {}. Valid: create, delete, list, show, compare, add-op, remove-op",
                other
            );
        }
    }

    Ok(())
}

/// Build the operation described by `args`
fn build_op(graph: &EcosystemGraph, args: &OpArgs) -> Result<ChangeOp> {
    let endpoints = || match (args.from.as_deref(), args.to.as_deref()) {
        (Some(from), Some(to)) => Ok((from, to)),
        _ => anyhow::bail!("--from and --to are required"),
    };
    let annotated = || match (args.target.as_deref(), args.aspect.as_deref()) {
        (Some(target), Some(aspect)) => Ok((target, aspect)),
        _ => anyhow::bail!("--target and --aspect are required"),
    };
    match args.op.as_deref() {
        Some("add-edge") => {
            let (from, to) = endpoints()?;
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
                anyhow::bail!("Edge already exists: {}", edge.id);
            }
            Ok(ChangeOp::AddEdge { edge })
        }
        Some("remove-edge") => {
            if let Some(id) = &args.edge {
                return Ok(ChangeOp::RemoveEdge {
                    edge_id: id.clone(),
                });
            }
            let (from, to) = endpoints()?;
            let (from, to) = (resolve_repo_id(graph, from)?, resolve_repo_id(graph, to)?);
            let ids: Vec<_> = graph
                .edges()
                .iter()
                .filter(|e| e.from == from && e.to == to)
                .map(|e| e.id.clone())
                .collect();
            match ids.as_slice() {
                [] => anyhow::bail!("No edge from {} to {}", from, to),
                [id] => Ok(ChangeOp::RemoveEdge {
                    edge_id: id.clone(),
                }),
                _ => anyhow::bail!("Several edges match; choose one with --edge: {:?}", ids),
            }
        }
        Some("set-group") => {
            let group = args
                .group
                .as_deref()
                .ok_or_else(|| anyhow::anyhow!("--group is required"))?;
            let group_id = graph
                .groups()
                .iter()
                .find(|g| g.id == group || g.name == group)
                .map(|g| g.id.clone())
                .ok_or_else(|| anyhow::anyhow!("Group not found: {}", group))?;
            let members = args
                .repos
                .iter()
                .map(|r| resolve_repo_id(graph, r))
                .collect::<Result<_>>()?;
            Ok(ChangeOp::SetGroupMembership { group_id, members })
        }
        Some("add-annotation") => {
            let (target, aspect) = annotated()?;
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
            let (target, aspect) = annotated()?;
            let (target, aspect_id) = (resolve_target(graph, target)?, graph.resolve_aspect(aspect)?);
            let annotations = graph.aspects.annotations.iter();
            let found = annotations
                .filter(|a| a.target == target && a.aspect_id == aspect_id)
                .map(|a| a.id.clone())
                .next();
            Ok(ChangeOp::RemoveAnnotation {
                annotation_id: found
                    .ok_or_else(|| anyhow::anyhow!("No {} annotation on {}", aspect, target))?,
            })
        }
        Some(other) => anyhow::bail!(
            "Unknown operation: {}. Valid: add-edge, remove-edge, set-group, add-annotation, remove-annotation",
            other
        ),
        None => anyhow::bail!("--op is required: add-edge, remove-edge, set-group, add-annotation or remove-annotation"),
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

/// Scenarios whose operations no longer fit the graph
fn broken(graph: &EcosystemGraph) -> Vec<String> {
    let scenarios = graph.store.scenarios.iter();
    scenarios
        .filter(|s| graph.with_scenario(&s.id).is_err())
        .map(|s| s.id.clone())
        .collect()
}

/// Refuse an edit that breaks a scenario which applied before it.
///
/// Scenarios that were already broken do not count, so they can be repaired.
fn check_none_broken(graph: &EcosystemGraph, before: &[String]) -> Result<()> {
    let mut new = broken(graph);
    new.retain(|id| !before.contains(id));
    if !new.is_empty() {
        anyhow::bail!("This would break: {}", new.join(", "));
    }
    Ok(())
}

/// Convert a name to a slug for IDs
fn slug(name: &str) -> String {
    name.to_lowercase()
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { '-' })
        .collect::<String>()
        .trim_matches('-')
        .to_string()
}

/// Get the data directory
fn get_data_dir() -> Result<PathBuf> {
    if let Ok(dir) = std::env::var("REPOSYSTEM_DATA_DIR") {
        return Ok(PathBuf::from(dir));
    }

    let data_dir = directories::ProjectDirs::from("org", "hyperpolymath", "reposystem")
        .map(|dirs| dirs.data_dir().to_path_buf())
        .unwrap_or_else(|| {
            std::env::current_dir()
                .unwrap_or_else(|_| PathBuf::from("."))
                .join(".reposystem")
        });

    Ok(data_dir)
}

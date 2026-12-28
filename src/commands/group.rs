// SPDX-License-Identifier: MPL-2.0
// SPDX-FileCopyrightText: 2025 Jonathan D.A. Jewell
//! Group management commands - create clusters of related repositories

use super::{load_graph, slug};
use crate::graph::EcosystemGraph;
use crate::types::Group;
use anyhow::{anyhow, bail, Context, Result};
use std::path::Path;

/// Run group command
///
/// # Errors
/// Returns an error if the action or its arguments are not valid, or if the
/// graph cannot be loaded or saved.
pub fn run(action: &str, name: Option<&str>, repos: &[String]) -> Result<()> {
    let (data_dir, mut graph) = load_graph()?;
    let name = || name.context("Group name is required");

    match action {
        "create" | "new" => create(&mut graph, &data_dir, name()?, repos),
        "add" => add_members(&mut graph, &data_dir, name()?, repos),
        "remove" | "rm" => remove_members(&mut graph, &data_dir, name()?, repos),
        "delete" => delete(&mut graph, &data_dir, name()?),
        "list" | "ls" => {
            list(&graph);
            Ok(())
        }
        "show" => show(&graph, name()?),
        other => bail!("Unknown action: {other}. Valid: create, add, remove, delete, list, show"),
    }
}

fn create(graph: &mut EcosystemGraph, data_dir: &Path, name: &str, repos: &[String]) -> Result<()> {
    let group_id = group_id(name);
    let members = resolve_repo_ids(graph, repos)?;
    let member_count = members.len();

    graph.add_group(Group {
        kind: "Group".into(),
        id: group_id.clone(),
        name: name.into(),
        description: None,
        members,
    });
    graph.save(data_dir)?;

    println!("Created group: {name} ({group_id})");
    if member_count > 0 {
        println!("  members: {member_count}");
    }
    Ok(())
}

fn add_members(
    graph: &mut EcosystemGraph,
    data_dir: &Path,
    name: &str,
    repos: &[String],
) -> Result<()> {
    // Resolve repo IDs first (before mutable borrow)
    let repo_ids = resolve_repo_ids(graph, repos)?;
    let group = group_mut(graph, name)?;

    for repo_id in repo_ids {
        if group.members.contains(&repo_id) {
            println!("{} already in {}", repo_id, group.name);
        } else {
            println!("Added {} to {}", repo_id, group.name);
            group.members.push(repo_id);
        }
    }

    graph.save(data_dir)
}

fn remove_members(
    graph: &mut EcosystemGraph,
    data_dir: &Path,
    name: &str,
    repos: &[String],
) -> Result<()> {
    // Resolve repo IDs first (before mutable borrow)
    let repo_ids = resolve_repo_ids(graph, repos)?;
    let group = group_mut(graph, name)?;

    for repo_id in repo_ids {
        let before = group.members.len();
        group.members.retain(|m| m != &repo_id);
        if group.members.len() < before {
            println!("Removed {} from {}", repo_id, group.name);
        } else {
            println!("{} not in {}", repo_id, group.name);
        }
    }

    graph.save(data_dir)
}

fn delete(graph: &mut EcosystemGraph, data_dir: &Path, name: &str) -> Result<()> {
    let group_id = group_id(name);

    let before = graph.store.groups.len();
    graph
        .store
        .groups
        .retain(|g| g.id != group_id && g.name != name);

    if graph.store.groups.len() < before {
        graph.save(data_dir)?;
        println!("Deleted group: {name}");
    } else {
        println!("Group not found: {name}");
    }
    Ok(())
}

fn list(graph: &EcosystemGraph) {
    if graph.store.groups.is_empty() {
        println!("No groups defined. Use 'reposystem group create <name>' to create one.");
        return;
    }

    println!("Groups ({}):", graph.store.groups.len());
    for group in &graph.store.groups {
        println!("  {} ({} members)", group.name, group.members.len());
        for member in &group.members {
            println!("    - {}", graph.repo_name(member));
        }
    }
}

fn show(graph: &EcosystemGraph, name: &str) -> Result<()> {
    let group_id = group_id(name);
    let group = graph
        .store
        .groups
        .iter()
        .find(|g| g.id == group_id || g.name == name)
        .ok_or_else(|| anyhow!("Group not found: {name}"))?;

    println!("Group: {}", group.name);
    println!("  id: {}", group.id);
    if let Some(desc) = &group.description {
        println!("  description: {desc}");
    }
    println!("  members ({}):", group.members.len());
    for member in &group.members {
        if let Some(r) = graph.get_repo(member) {
            println!("    {} [{}]", r.name, r.id);
        } else {
            println!("    {member} (not found)");
        }
    }
    Ok(())
}

fn group_id(name: &str) -> String {
    format!("group:{}", slug(name))
}

fn group_mut<'a>(graph: &'a mut EcosystemGraph, name: &str) -> Result<&'a mut Group> {
    let group_id = group_id(name);
    graph
        .store
        .groups
        .iter_mut()
        .find(|g| g.id == group_id || g.name == name)
        .ok_or_else(|| anyhow!("Group not found: {name}"))
}

fn resolve_repo_ids(graph: &EcosystemGraph, repos: &[String]) -> Result<Vec<String>> {
    repos.iter().map(|r| resolve_repo_id(graph, r)).collect()
}

/// Resolve a repo name or ID to a full ID
fn resolve_repo_id(graph: &EcosystemGraph, name_or_id: &str) -> Result<String> {
    if name_or_id.starts_with("repo:") {
        if graph.get_repo(name_or_id).is_some() {
            return Ok(name_or_id.to_string());
        }
        bail!("Repo not found: {name_or_id}");
    }

    let matches: Vec<_> = graph
        .repos()
        .iter()
        .filter(|r| r.name == name_or_id)
        .collect();

    match matches.len() {
        0 => bail!("No repo found: {name_or_id}"),
        1 => Ok(matches[0].id.clone()),
        _ => {
            eprintln!("Multiple repos match '{name_or_id}':");
            for r in &matches {
                eprintln!("  {} ({})", r.name, r.id);
            }
            bail!("Ambiguous repo name. Use full ID.");
        }
    }
}

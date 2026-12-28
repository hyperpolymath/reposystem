// SPDX-License-Identifier: MPL-2.0
// SPDX-FileCopyrightText: 2025 Jonathan D.A. Jewell
//! Scan command - discovers git repositories and builds the ecosystem graph

use crate::graph::EcosystemGraph;
use crate::scanner::{scan_path, ScanConfig};
use crate::types::Forge;
use anyhow::{Context, Result};
use std::path::Path;
use tracing::info;

/// What to look for, and how far to look
#[derive(Debug, Clone, Copy, Default)]
pub struct ScanArgs {
    /// Look only at the directories just below the path
    pub shallow: bool,
    /// Read each repository's metadata
    pub deep: bool,
    /// Report groups of repositories that look like one workspace
    pub detect_workspaces: bool,
}

/// Run the scan command
///
/// # Errors
/// Returns an error if the path cannot be scanned or the graph cannot be saved.
pub fn run(path: &Path, args: ScanArgs, json: bool) -> Result<()> {
    info!("Scanning: {:?}", path);

    // Build scan config from flags
    let config = ScanConfig {
        max_depth: if args.shallow { 2 } else { 0 },
        follow_symlinks: false,
        deep: args.deep,
        ..Default::default()
    };

    // Perform the scan
    let results =
        scan_path(path, &config).with_context(|| format!("Failed to scan {}", path.display()))?;

    if results.is_empty() {
        if json {
            println!("{}", EcosystemGraph::new().to_json()?);
        } else {
            println!("No git repositories found in {}", path.display());
        }
        return Ok(());
    }

    // Build the ecosystem graph
    let mut graph = EcosystemGraph::new();

    for result in &results {
        graph.add_repo(result.repo.clone());

        // Report any warnings
        for warning in &result.warnings {
            eprintln!("  Warning for {}: {}", result.repo.name, warning);
        }
    }

    // Human-readable summary (suppressed in --json mode so stdout stays pure JSON).
    if !json {
        println!("Found {} repositories:", graph.node_count());
        println!();

        for repo in graph.repos() {
            let forge_info = if repo.forge == Forge::Local {
                "local".to_string()
            } else {
                format!("{}/{}", repo.owner, repo.name)
            };

            println!("  {} [{}:{}]", repo.name, repo.forge.code(), forge_info);

            if !repo.tags.is_empty() {
                println!("    tags: {}", repo.tags.join(", "));
            }
        }

        println!();
    }

    // Determine data directory
    let data_dir = super::data_dir()?;
    graph
        .save(&data_dir)
        .with_context(|| format!("Failed to save graph to {}", data_dir.display()))?;

    if json {
        println!("{}", graph.to_json()?);
    } else {
        println!("Graph saved to {}", data_dir.display());
    }

    // If workspace detection is requested, look for monorepos
    if args.detect_workspaces && !json {
        detect_and_report_workspaces(&graph);
    }

    Ok(())
}

/// Detect and report workspace patterns
fn detect_and_report_workspaces(graph: &EcosystemGraph) {
    // Look for Cargo workspaces
    let rust_repos: Vec<_> = graph
        .repos()
        .iter()
        .filter(|r| r.tags.contains(&"rust".to_string()))
        .collect();

    if rust_repos.len() > 1 {
        println!(
            "Potential Cargo workspace detected ({} Rust repos)",
            rust_repos.len()
        );
    }

    // Look for npm/deno workspaces
    let js_repos: Vec<_> = graph
        .repos()
        .iter()
        .filter(|r| {
            r.tags.contains(&"javascript".to_string()) || r.tags.contains(&"deno".to_string())
        })
        .collect();

    if js_repos.len() > 1 {
        println!(
            "Potential JS/Deno workspace detected ({} repos)",
            js_repos.len()
        );
    }
}

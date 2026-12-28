// SPDX-License-Identifier: MPL-2.0
// SPDX-FileCopyrightText: 2025 Jonathan D.A. Jewell
//! Weak link detection - identify risky or fragile edges in the ecosystem

use super::load_graph;
use crate::graph::EcosystemGraph;
use crate::types::{Edge, Polarity};
use anyhow::Result;
use std::cmp::Reverse;
use std::collections::HashMap;

/// A detected weak link in the ecosystem
#[derive(Debug)]
struct WeakLink {
    /// The edge or repo involved
    target_id: String,
    /// Human-readable target name
    target_name: String,
    /// Why this is considered weak
    reason: String,
    /// Severity level (1-3)
    severity: u8,
    /// Related aspect
    aspect: String,
}

/// Identify weak links in the ecosystem graph
///
/// # Errors
/// Returns an error if the severity is unknown or the graph cannot be loaded.
pub fn run(aspect: Option<&str>, severity: Option<&str>) -> Result<()> {
    let (_, graph) = load_graph()?;

    let min_severity: u8 = match severity {
        None | Some("low" | "1") => 1, // Show all by default
        Some("medium" | "2") => 2,
        Some("high" | "3") => 3,
        Some(other) => {
            anyhow::bail!("Unknown severity: {other}. Valid: low, medium, high (or 1-3)")
        }
    };
    let aspect_id = aspect.map(|a| format!("aspect:{}", a.to_lowercase()));

    let mut weak_links = annotated_risks(&graph, aspect_id.as_deref(), min_severity);
    add_single_points_of_failure(&graph, &mut weak_links);
    add_edges_without_evidence(&graph, &mut weak_links);

    weak_links.retain(|w| w.severity >= min_severity);
    // Highest severity first
    weak_links.sort_by_key(|w| Reverse(w.severity));

    print_weak_links(&weak_links, min_severity);
    Ok(())
}

/// Repos and edges with risk annotations of at least `min_severity`
fn annotated_risks(
    graph: &EcosystemGraph,
    aspect_id: Option<&str>,
    min_severity: u8,
) -> Vec<WeakLink> {
    graph
        .aspects
        .annotations
        .iter()
        .filter(|a| a.polarity == Polarity::Risk && a.weight >= min_severity)
        .filter(|a| aspect_id.map_or(true, |id| a.aspect_id == id))
        .map(|a| WeakLink {
            target_id: a.target.clone(),
            target_name: target_name(graph, &a.target),
            reason: a.reason.clone(),
            severity: a.weight,
            aspect: graph.aspect_name(&a.aspect_id).replace("aspect:", ""),
        })
        .collect()
}

/// Repos with many incoming edges but no reliability strength
fn add_single_points_of_failure(graph: &EcosystemGraph, weak_links: &mut Vec<WeakLink>) {
    let mut incoming_counts: HashMap<&str, usize> = HashMap::new();
    for edge in &graph.store.edges {
        *incoming_counts.entry(&edge.to).or_insert(0) += 1;
    }

    for (repo_id, count) in incoming_counts {
        if count < 3 {
            continue;
        }

        let has_reliability_strength = graph.aspects.annotations.iter().any(|a| {
            a.target == repo_id
                && a.aspect_id == "aspect:reliability"
                && a.polarity == Polarity::Strength
        });
        let already_listed = weak_links
            .iter()
            .any(|w| w.target_id == repo_id && w.aspect == "Reliability");

        if !has_reliability_strength && !already_listed {
            weak_links.push(WeakLink {
                target_id: repo_id.to_string(),
                target_name: graph.repo_name(repo_id).to_string(),
                reason: format!("Single point of failure: {count} repos depend on this"),
                severity: if count >= 5 { 3 } else { 2 },
                aspect: "Reliability".into(),
            });
        }
    }
}

fn add_edges_without_evidence(graph: &EcosystemGraph, weak_links: &mut Vec<WeakLink>) {
    let edges = graph.store.edges.iter();
    weak_links.extend(edges.filter(|e| e.evidence.is_empty()).map(|e| WeakLink {
        target_id: e.id.clone(),
        target_name: edge_name(graph, e),
        reason: "Edge has no evidence".into(),
        severity: 1,
        aspect: "Maintainability".into(),
    }));
}

/// Name of a repo, or the names an edge joins
fn target_name(graph: &EcosystemGraph, target: &str) -> String {
    if target.starts_with("edge:") {
        if let Some(edge) = graph.store.edges.iter().find(|e| e.id == target) {
            return edge_name(graph, edge);
        }
    }
    graph.repo_name(target).to_string()
}

fn edge_name(graph: &EcosystemGraph, edge: &Edge) -> String {
    format!(
        "{} -> {}",
        graph.repo_name(&edge.from),
        graph.repo_name(&edge.to)
    )
}

fn print_weak_links(weak_links: &[WeakLink], min_severity: u8) {
    if weak_links.is_empty() {
        println!("No weak links found.");
        if min_severity > 1 {
            println!("  (try lowering severity filter)");
        }
        return;
    }

    println!("Weak links ({}):", weak_links.len());
    println!();

    for link in weak_links {
        let severity_icon = match link.severity {
            3 => "!!!",
            2 => "!! ",
            _ => "!  ",
        };

        println!("{} [{}] {}", severity_icon, link.aspect, link.target_name);
        println!("    {}", link.reason);
    }

    println!();
    println!("Legend: !!! = high, !! = medium, ! = low");
}

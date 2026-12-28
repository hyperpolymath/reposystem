// SPDX-License-Identifier: MPL-2.0
// SPDX-FileCopyrightText: 2025 Jonathan D.A. Jewell
//! Aspect tagging commands - annotate repos and edges with aspect weights

use super::load_graph;
use crate::graph::EcosystemGraph;
use crate::types::{AnnotationSource, AspectAnnotation, Evidence, Polarity};
use anyhow::{Context, Result};
use chrono::Utc;
use sha2::{Digest, Sha256};
use std::path::Path;

/// Run aspect command
///
/// # Errors
/// Returns an error if the action or its arguments are not valid, or if the
/// graph cannot be loaded or saved.
pub fn run(
    action: &str,
    target: Option<&str>,
    aspect: Option<&str>,
    args: AspectArgs,
) -> Result<()> {
    let (data_dir, mut graph) = load_graph()?;
    let target = || target.context("--target is required");
    let required_aspect = || aspect.context("--aspect is required");

    match action {
        "tag" | "add" => tag(&mut graph, &data_dir, target()?, required_aspect()?, args),
        "remove" | "rm" => remove(&mut graph, &data_dir, target()?, required_aspect()?),
        "list" | "ls" => {
            list(&graph);
            Ok(())
        }
        "show" => show(&graph, target()?),
        "filter" => {
            filter(&graph, aspect.unwrap_or("security"));
            Ok(())
        }
        other => anyhow::bail!("Unknown action: {other}. Valid: tag, remove, list, show, filter"),
    }
}

fn tag(
    graph: &mut EcosystemGraph,
    data_dir: &Path,
    target: &str,
    aspect_name: &str,
    args: AspectArgs,
) -> Result<()> {
    let annotation = build_annotation(graph, target, aspect_name, args)?;
    let (weight, polarity) = (annotation.weight, annotation.polarity);
    let target_id = annotation.target.clone();

    // Check if annotation already exists, update if so
    if let Some(existing) = graph
        .aspects
        .annotations
        .iter_mut()
        .find(|a| a.target == annotation.target && a.aspect_id == annotation.aspect_id)
    {
        *existing = annotation;
        println!("Updated annotation on {target_id} for {aspect_name}");
    } else {
        graph.aspects.annotations.push(annotation);
        println!("Added {aspect_name} annotation to {target_id}");
    }

    println!("  weight: {weight}/3");
    println!("  polarity: {polarity:?}");

    graph.save(data_dir)
}

fn remove(
    graph: &mut EcosystemGraph,
    data_dir: &Path,
    target: &str,
    aspect_name: &str,
) -> Result<()> {
    let target_id = resolve_target(graph, target)?;
    let aspect_id = format!("aspect:{}", aspect_name.to_lowercase());

    let before = graph.aspects.annotations.len();
    graph
        .aspects
        .annotations
        .retain(|a| !(a.target == target_id && a.aspect_id == aspect_id));

    if graph.aspects.annotations.len() < before {
        graph.save(data_dir)?;
        println!("Removed {aspect_name} annotation from {target_id}");
    } else {
        println!("No {aspect_name} annotation found on {target_id}");
    }
    Ok(())
}

fn list(graph: &EcosystemGraph) {
    println!("Available aspects:");
    for aspect in &graph.aspects.aspects {
        let count = graph
            .aspects
            .annotations
            .iter()
            .filter(|a| a.aspect_id == aspect.id)
            .count();
        println!(
            "  {} - {} ({} annotations)",
            aspect.name, aspect.description, count
        );
    }
}

fn show(graph: &EcosystemGraph, target: &str) -> Result<()> {
    let target_id = resolve_target(graph, target)?;

    let annotations: Vec<_> = graph
        .aspects
        .annotations
        .iter()
        .filter(|a| a.target == target_id)
        .collect();

    if annotations.is_empty() {
        println!("No annotations on {target_id}");
        return Ok(());
    }

    println!("Annotations on {target_id}:");
    for ann in annotations {
        let aspect_name = graph.aspect_name(&ann.aspect_id);
        println!("  {} [{}/3, {:?}]", aspect_name, ann.weight, ann.polarity);
        println!("    reason: {}", ann.reason);
    }
    Ok(())
}

/// Show the repos and edges annotated with an aspect
fn filter(graph: &EcosystemGraph, aspect_name: &str) {
    let aspect_id = format!("aspect:{}", aspect_name.to_lowercase());

    let annotations: Vec<_> = graph
        .aspects
        .annotations
        .iter()
        .filter(|a| a.aspect_id == aspect_id)
        .collect();

    if annotations.is_empty() {
        println!("No {aspect_name} annotations found");
        return;
    }

    println!("{} view ({} annotations):", aspect_name, annotations.len());
    for ann in annotations {
        let icon = match ann.polarity {
            Polarity::Risk => "⚠",
            Polarity::Strength => "✓",
            Polarity::Neutral => "○",
        };

        println!(
            "  {} {} [weight: {}] - {}",
            icon,
            graph.repo_name(&ann.target),
            ann.weight,
            ann.reason
        );
    }
}

/// Additional arguments for aspect commands
#[derive(Default)]
pub struct AspectArgs {
    /// Weight of the annotation (0-3)
    pub weight: Option<u8>,
    /// Polarity: risk, strength, or neutral
    pub polarity: Option<String>,
    /// Human-readable reason for the annotation
    pub reason: Option<String>,
    /// Evidence reference (file path, URL, etc.)
    pub evidence: Option<String>,
}

/// Build an annotation of a repo or edge, without adding it to the graph.
pub(crate) fn build_annotation(
    graph: &EcosystemGraph,
    target: &str,
    aspect: &str,
    args: AspectArgs,
) -> Result<AspectAnnotation> {
    let target = resolve_target(graph, target)?;
    let aspect_id = graph.resolve_aspect(aspect)?;
    let polarity = match args.polarity.as_deref().unwrap_or("neutral") {
        "risk" | "weakness" | "concern" => Polarity::Risk,
        "strength" | "positive" => Polarity::Strength,
        "neutral" | "observation" => Polarity::Neutral,
        other => anyhow::bail!("Unknown polarity: {other}. Valid: risk, strength, neutral"),
    };
    let evidence = args.evidence.into_iter().map(|reference| Evidence {
        evidence_type: "manual".into(),
        reference,
        excerpt: None,
        confidence: 1.0,
    });

    Ok(AspectAnnotation {
        kind: "AspectAnnotation".into(),
        id: generate_annotation_id(&target, &aspect_id),
        target,
        aspect_id,
        weight: args.weight.unwrap_or(1).min(3),
        polarity,
        reason: args.reason.unwrap_or_else(|| "Manual annotation".into()),
        evidence: evidence.collect(),
        source: AnnotationSource {
            mode: "manual".into(),
            who: "user".into(),
            when: Utc::now(),
            rule_id: None,
        },
    })
}

/// Resolve a target name to ID (repo or edge)
pub(crate) fn resolve_target(graph: &EcosystemGraph, target: &str) -> Result<String> {
    // Check if it's already a full ID
    if target.starts_with("repo:") || target.starts_with("edge:") {
        return Ok(target.to_string());
    }

    // Try to find a repo by name
    let matches: Vec<_> = graph.repos().iter().filter(|r| r.name == target).collect();

    match matches.len() {
        0 => anyhow::bail!("No repo found: {target}"),
        1 => Ok(matches[0].id.clone()),
        _ => {
            eprintln!("Multiple repos match '{target}':");
            for r in &matches {
                eprintln!("  {} ({})", r.name, r.id);
            }
            anyhow::bail!("Ambiguous name. Use full ID.");
        }
    }
}

/// Generate a deterministic annotation ID
fn generate_annotation_id(target: &str, aspect_id: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(target.as_bytes());
    hasher.update(aspect_id.as_bytes());
    let hash = hex::encode(hasher.finalize());
    format!("aa:{}", &hash[..8])
}

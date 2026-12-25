// SPDX-License-Identifier: MPL-2.0
// SPDX-FileCopyrightText: 2025 Jonathan D.A. Jewell
//! Export command - exports the ecosystem graph to various formats

use crate::graph::EcosystemGraph;
use anyhow::{Context, Result};
use std::fs;
use std::io::Write;
use std::path::PathBuf;
use tracing::info;

/// Supported export formats
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportFormat {
    /// Graphviz DOT format
    Dot,
    /// JSON format (GraphStore only)
    Json,
    /// Unified estate-export envelope (all stores + estates + seams).
    /// This is what the front-ends (web/GUI/TUI) consume.
    EstateJson,
    /// YAML format (GraphStore only)
    Yaml,
    /// TOML format (GraphStore only)
    Toml,
}

impl ExportFormat {
    /// Parse format from string
    pub fn from_str(s: &str) -> Option<Self> {
        match s.to_lowercase().as_str() {
            "dot" | "graphviz" => Some(Self::Dot),
            "json" => Some(Self::Json),
            "estate-json" | "estate" => Some(Self::EstateJson),
            "yaml" | "yml" => Some(Self::Yaml),
            "toml" => Some(Self::Toml),
            _ => None,
        }
    }

    /// Get file extension for format
    pub fn extension(&self) -> &'static str {
        match self {
            Self::Dot => "dot",
            Self::Json | Self::EstateJson => "json",
            Self::Yaml => "yaml",
            Self::Toml => "toml",
        }
    }
}

/// Run the export command
pub fn run(
    format: &str,
    output: Option<PathBuf>,
    aspect: Option<String>,
    scenario: Option<&str>,
) -> Result<()> {
    info!("Exporting to {}", format);

    let export_format = ExportFormat::from_str(format).ok_or_else(|| {
        anyhow::anyhow!(
            "Unknown export format: {}. Supported: dot, json, estate-json, yaml, toml",
            format
        )
    })?;

    // Load the graph
    let data_dir = crate::commands::data_dir()?;
    let mut graph = EcosystemGraph::load(&data_dir)
        .with_context(|| format!("Failed to load graph from {}", data_dir.display()))?;

    if graph.is_empty() {
        eprintln!("Warning: Graph is empty. Run 'reposystem scan' first.");
    }

    // Apply the scenario first, so that the filter sees its changes
    if let Some(scenario) = scenario {
        graph = graph.with_scenario(scenario)?;
    }

    // Apply aspect filter if specified
    if let Some(ref aspect_name) = aspect {
        info!("Filtering by aspect: {}", aspect_name);
        graph = graph.filter_by_aspect(aspect_name)?;
        if graph.is_empty() {
            eprintln!("Warning: No repos are annotated with aspect {aspect_name}.");
        }
    }

    // Generate output
    let content = match export_format {
        ExportFormat::Dot => graph.to_dot(),
        ExportFormat::Json => graph.to_json()?,
        ExportFormat::EstateJson => graph.to_estate_export()?,
        ExportFormat::Yaml => graph.to_yaml()?,
        ExportFormat::Toml => graph.to_toml()?,
    };

    // Write output
    match output {
        Some(path) => {
            fs::write(&path, &content)
                .with_context(|| format!("Failed to write to {}", path.display()))?;
            println!("Exported to {}", path.display());
        }
        None => {
            // Write to stdout
            let mut stdout = std::io::stdout().lock();
            stdout.write_all(content.as_bytes())?;
            stdout.write_all(b"\n")?;
        }
    }

    Ok(())
}

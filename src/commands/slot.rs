// SPDX-License-Identifier: MPL-2.0
// SPDX-FileCopyrightText: 2025 Jonathan D.A. Jewell
//! Slot and provider management commands

use super::load_graph;
use crate::graph::EcosystemGraph;
use crate::types::{BindingMode, Provider, ProviderType, Slot, SlotBinding};
use anyhow::{anyhow, bail, Context, Result};
use chrono::Utc;
use std::path::Path;

/// Arguments for slot commands
pub struct SlotArgs {
    /// Slot category
    pub category: Option<String>,
    /// Interface version
    pub version: Option<String>,
    /// Description
    pub description: Option<String>,
    /// Required capabilities (comma-separated)
    pub capabilities: Option<String>,
}

/// Arguments for provider commands
pub struct ProviderArgs {
    /// Slot ID this provider satisfies
    pub slot: Option<String>,
    /// Provider type
    pub provider_type: Option<String>,
    /// Repository ID (for local providers)
    pub repo: Option<String>,
    /// External URI (for ecosystem/external providers)
    pub uri: Option<String>,
    /// Interface version
    pub version: Option<String>,
    /// Capabilities (comma-separated)
    pub capabilities: Option<String>,
    /// Priority
    pub priority: Option<i32>,
    /// Is fallback
    pub fallback: bool,
}

/// Arguments for binding commands
pub struct BindingArgs {
    /// Consumer repository
    pub consumer: Option<String>,
    /// Slot ID
    pub slot: Option<String>,
    /// Provider ID
    pub provider: Option<String>,
}

/// Run slot command
///
/// # Errors
/// Returns an error if the action or its arguments are not valid, or if the
/// graph cannot be loaded or saved.
pub fn run_slot(action: &str, name: Option<&str>, args: SlotArgs) -> Result<()> {
    let (data_dir, mut graph) = load_graph()?;

    match action {
        "create" | "new" => {
            let name = name.context("Slot name is required")?;
            create_slot(&mut graph, &data_dir, name, args)
        }
        "delete" | "rm" => {
            let name = name.context("Slot name or ID is required")?;
            delete_slot(&mut graph, &data_dir, name)
        }
        "list" | "ls" => {
            list_slots(&graph);
            Ok(())
        }
        "show" => show_slot(&graph, name.context("Slot name or ID is required")?),
        other => bail!("Unknown slot action: {other}. Valid: create, delete, list, show"),
    }
}

fn create_slot(
    graph: &mut EcosystemGraph,
    data_dir: &Path,
    name: &str,
    args: SlotArgs,
) -> Result<()> {
    let category = args
        .category
        .context("Slot category is required (--category)")?;

    let slot_id = Slot::generate_id(&category, name);

    // Check if slot already exists
    if graph.slots.slots.iter().any(|s| s.id == slot_id) {
        bail!("Slot already exists: {slot_id}");
    }

    graph.slots.slots.push(Slot {
        kind: "Slot".into(),
        id: slot_id.clone(),
        name: name.into(),
        category: category.clone(),
        description: args.description.unwrap_or_else(|| format!("{name} slot")),
        interface_version: args.version,
        required_capabilities: parse_capabilities(args.capabilities.as_deref()),
    });
    graph.save(data_dir)?;

    println!("Created slot: {name} ({slot_id})");
    println!("  category: {category}");
    Ok(())
}

fn delete_slot(graph: &mut EcosystemGraph, data_dir: &Path, name: &str) -> Result<()> {
    // Find by ID or name
    let slot_id = if name.starts_with("slot:") {
        name.to_string()
    } else {
        graph
            .slots
            .slots
            .iter()
            .find(|s| s.name == name)
            .map(|s| s.id.clone())
            .ok_or_else(|| anyhow!("Slot not found: {name}"))?
    };

    // Check if any providers use this slot
    let providers: Vec<_> = graph
        .slots
        .providers
        .iter()
        .filter(|p| p.slot_id == slot_id)
        .map(|p| p.name.clone())
        .collect();

    if !providers.is_empty() {
        bail!("Cannot delete slot '{name}': has providers: {providers:?}");
    }

    let before = graph.slots.slots.len();
    graph.slots.slots.retain(|s| s.id != slot_id);

    if graph.slots.slots.len() < before {
        graph.save(data_dir)?;
        println!("Deleted slot: {name}");
    } else {
        println!("Slot not found: {name}");
    }
    Ok(())
}

fn list_slots(graph: &EcosystemGraph) {
    if graph.slots.slots.is_empty() {
        println!(
            "No slots defined. Use 'reposystem slot create <name> --category <cat>' to create one."
        );
        return;
    }

    println!("Slots ({}):", graph.slots.slots.len());
    for slot in &graph.slots.slots {
        let provider_count = graph.slots.providers_for_slot(&slot.id).len();
        let version_info = slot
            .interface_version
            .as_ref()
            .map(|v| format!(" ({v})"))
            .unwrap_or_default();

        println!(
            "  {}{} - {} providers",
            slot.id, version_info, provider_count
        );
        if !slot.required_capabilities.is_empty() {
            println!("    requires: {:?}", slot.required_capabilities);
        }
    }
}

fn show_slot(graph: &EcosystemGraph, name: &str) -> Result<()> {
    let slot = graph
        .slots
        .slots
        .iter()
        .find(|s| s.id == name || s.name == name || s.id.ends_with(&format!(".{name}")))
        .ok_or_else(|| anyhow!("Slot not found: {name}"))?;

    println!("Slot: {}", slot.name);
    println!("  id: {}", slot.id);
    println!("  category: {}", slot.category);
    println!("  description: {}", slot.description);
    if let Some(v) = &slot.interface_version {
        println!("  interface version: {v}");
    }
    if !slot.required_capabilities.is_empty() {
        println!("  required capabilities: {:?}", slot.required_capabilities);
    }

    let providers = graph.slots.providers_for_slot(&slot.id);
    if providers.is_empty() {
        println!("  providers: (none)");
    } else {
        println!("  providers ({}):", providers.len());
        for p in providers {
            println!(
                "    {} ({}, priority: {}){}",
                p.name,
                provider_type_name(p.provider_type),
                p.priority,
                fallback_suffix(p)
            );
        }
    }

    let bindings: Vec<_> = graph
        .slots
        .bindings
        .iter()
        .filter(|b| b.slot_id == slot.id)
        .collect();
    if !bindings.is_empty() {
        println!("  bindings ({}):", bindings.len());
        for b in bindings {
            let consumer_name = graph.repo_name(&b.consumer_id);
            let provider_name = graph.provider_name(&b.provider_id);
            println!("    {consumer_name} -> {provider_name}");
        }
    }
    Ok(())
}

/// Run provider command
///
/// # Errors
/// Returns an error if the action or its arguments are not valid, or if the
/// graph cannot be loaded or saved.
pub fn run_provider(action: &str, name: Option<&str>, args: ProviderArgs) -> Result<()> {
    let (data_dir, mut graph) = load_graph()?;

    match action {
        "create" | "new" => {
            let name = name.context("Provider name is required")?;
            create_provider(&mut graph, &data_dir, name, args)
        }
        "delete" | "rm" => {
            let name = name.context("Provider name or ID is required")?;
            delete_provider(&mut graph, &data_dir, name)
        }
        "list" | "ls" => {
            list_providers(&graph);
            Ok(())
        }
        "show" => show_provider(&graph, name.context("Provider name or ID is required")?),
        other => bail!("Unknown provider action: {other}. Valid: create, delete, list, show"),
    }
}

fn create_provider(
    graph: &mut EcosystemGraph,
    data_dir: &Path,
    name: &str,
    args: ProviderArgs,
) -> Result<()> {
    let slot_ref = args.slot.context("Slot ID is required (--slot)")?;
    let slot_id = resolve_slot_id(graph, &slot_ref)?;
    let provider_id = Provider::generate_id(&slot_id, name);

    // Check if provider already exists
    if graph.slots.providers.iter().any(|p| p.id == provider_id) {
        bail!("Provider already exists: {provider_id}");
    }

    let provider_type = match args.provider_type.as_deref() {
        None | Some("local") => ProviderType::Local,
        Some("ecosystem") => ProviderType::Ecosystem,
        Some("external") => ProviderType::External,
        Some("stub") => ProviderType::Stub,
        Some(other) => {
            bail!("Unknown provider type: {other}. Valid: local, ecosystem, external, stub")
        }
    };

    // Resolve repo ID if provided
    let repo_id = match &args.repo {
        Some(repo) => {
            Some(find_repo_id(graph, repo).ok_or_else(|| anyhow!("Repository not found: {repo}"))?)
        }
        None => None,
    };

    graph.slots.providers.push(Provider {
        kind: "Provider".into(),
        id: provider_id.clone(),
        name: name.into(),
        slot_id: slot_id.clone(),
        provider_type,
        repo_id,
        external_uri: args.uri,
        interface_version: args.version,
        capabilities: parse_capabilities(args.capabilities.as_deref()),
        priority: args.priority.unwrap_or(0),
        is_fallback: args.fallback,
    });
    graph.save(data_dir)?;

    println!("Created provider: {name} ({provider_id})");
    println!("  for slot: {slot_id}");
    Ok(())
}

fn delete_provider(graph: &mut EcosystemGraph, data_dir: &Path, name: &str) -> Result<()> {
    let provider_id = resolve_provider_id(graph, name)?;

    // Check if any bindings use this provider
    let bindings: Vec<_> = graph
        .slots
        .bindings_for_provider(&provider_id)
        .iter()
        .map(|b| b.consumer_id.clone())
        .collect();

    if !bindings.is_empty() {
        bail!("Cannot delete provider '{name}': used by bindings: {bindings:?}");
    }

    let before = graph.slots.providers.len();
    graph.slots.providers.retain(|p| p.id != provider_id);

    if graph.slots.providers.len() < before {
        graph.save(data_dir)?;
        println!("Deleted provider: {name}");
    } else {
        println!("Provider not found: {name}");
    }
    Ok(())
}

fn list_providers(graph: &EcosystemGraph) {
    if graph.slots.providers.is_empty() {
        println!("No providers defined. Use 'reposystem provider create <name> --slot <slot>' to create one.");
        return;
    }

    println!("Providers ({}):", graph.slots.providers.len());
    for provider in &graph.slots.providers {
        println!(
            "  {} ({}) - {} bindings{}",
            provider.id,
            provider_type_name(provider.provider_type),
            graph.slots.bindings_for_provider(&provider.id).len(),
            fallback_suffix(provider)
        );
    }
}

fn show_provider(graph: &EcosystemGraph, name: &str) -> Result<()> {
    let provider = graph
        .slots
        .providers
        .iter()
        .find(|p| p.id == name || p.name == name)
        .ok_or_else(|| anyhow!("Provider not found: {name}"))?;

    println!("Provider: {}", provider.name);
    println!("  id: {}", provider.id);
    println!("  slot: {}", provider.slot_id);
    println!("  type: {:?}", provider.provider_type);
    if let Some(repo_id) = &provider.repo_id {
        println!("  repo: {}", graph.repo_name(repo_id));
    }
    if let Some(uri) = &provider.external_uri {
        println!("  uri: {uri}");
    }
    if let Some(v) = &provider.interface_version {
        println!("  interface version: {v}");
    }
    if !provider.capabilities.is_empty() {
        println!("  capabilities: {:?}", provider.capabilities);
    }
    println!("  priority: {}", provider.priority);
    println!("  fallback: {}", provider.is_fallback);

    // Check compatibility with its slot
    let compat = graph
        .slots
        .check_compatibility(&provider.slot_id, &provider.id);
    println!("  compatibility: {} ({})", compat.compatible, compat.reason);

    let bindings = graph.slots.bindings_for_provider(&provider.id);
    if !bindings.is_empty() {
        println!("  used by ({}):", bindings.len());
        for b in bindings {
            println!("    {}", graph.repo_name(&b.consumer_id));
        }
    }
    Ok(())
}

/// Run binding command
///
/// # Errors
/// Returns an error if the action or its arguments are not valid, or if the
/// graph cannot be loaded or saved.
pub fn run_binding(action: &str, args: &BindingArgs) -> Result<()> {
    let (data_dir, mut graph) = load_graph()?;

    match action {
        "bind" | "create" => bind(&mut graph, &data_dir, args),
        "unbind" | "delete" | "rm" => unbind(&mut graph, &data_dir, args),
        "list" | "ls" => {
            list_bindings(&graph);
            Ok(())
        }
        "show" => show_bindings(&graph, args.consumer()?),
        other => bail!("Unknown binding action: {other}. Valid: bind, unbind, list, show"),
    }
}

impl BindingArgs {
    fn consumer(&self) -> Result<&str> {
        self.consumer
            .as_deref()
            .context("Consumer repo is required (--consumer)")
    }

    fn slot(&self) -> Result<&str> {
        self.slot.as_deref().context("Slot ID is required (--slot)")
    }

    fn provider(&self) -> Result<&str> {
        self.provider
            .as_deref()
            .context("Provider ID is required (--provider)")
    }
}

fn bind(graph: &mut EcosystemGraph, data_dir: &Path, args: &BindingArgs) -> Result<()> {
    let (consumer, slot_ref, provider_ref) = (args.consumer()?, args.slot()?, args.provider()?);

    let consumer_id = resolve_consumer_id(graph, consumer)?;
    let slot_id = resolve_slot_id(graph, slot_ref)?;
    let provider_id = resolve_provider_id(graph, provider_ref)?;

    // Verify provider exists and is for this slot
    let provider = graph
        .slots
        .providers
        .iter()
        .find(|p| p.id == provider_id)
        .ok_or_else(|| anyhow!("Provider not found: {provider_id}"))?;

    if provider.slot_id != slot_id {
        bail!(
            "Provider {} is for slot {}, not {}",
            provider_id,
            provider.slot_id,
            slot_id
        );
    }

    // Check compatibility
    let compat = graph.slots.check_compatibility(&slot_id, &provider_id);
    if !compat.compatible {
        bail!("Provider incompatible: {}", compat.reason);
    }

    // Replace the existing binding, if any
    let binding_id = SlotBinding::generate_id(&consumer_id, &slot_id);
    graph.slots.bindings.retain(|b| b.id != binding_id);
    graph.slots.bindings.push(SlotBinding {
        kind: "SlotBinding".into(),
        id: binding_id,
        consumer_id: consumer_id.clone(),
        slot_id: slot_id.clone(),
        provider_id: provider_id.clone(),
        mode: BindingMode::Manual,
        created_at: Utc::now(),
        created_by: "user".into(),
    });
    graph.save(data_dir)?;

    let consumer_name = graph.repo_name(&consumer_id);
    let provider_name = graph.provider_name(&provider_id);
    println!("Bound {consumer_name} to {slot_id} via {provider_name}");
    Ok(())
}

fn unbind(graph: &mut EcosystemGraph, data_dir: &Path, args: &BindingArgs) -> Result<()> {
    let (consumer, slot_ref) = (args.consumer()?, args.slot()?);

    let consumer_id = resolve_consumer_id(graph, consumer)?;
    // An unknown slot is used as given, so that its bindings can still be removed
    let slot_id = resolve_slot_id(graph, slot_ref).unwrap_or_else(|_| slot_ref.to_string());

    let binding_id = SlotBinding::generate_id(&consumer_id, &slot_id);
    let before = graph.slots.bindings.len();
    graph.slots.bindings.retain(|b| b.id != binding_id);

    if graph.slots.bindings.len() < before {
        graph.save(data_dir)?;
        println!("Removed binding for {consumer} from {slot_id}");
    } else {
        println!("No binding found for {consumer} on {slot_id}");
    }
    Ok(())
}

fn list_bindings(graph: &EcosystemGraph) {
    if graph.slots.bindings.is_empty() {
        println!("No bindings defined. Use 'reposystem binding bind --consumer <repo> --slot <slot> --provider <provider>' to create one.");
        return;
    }

    println!("Bindings ({}):", graph.slots.bindings.len());
    for binding in &graph.slots.bindings {
        let consumer_name = graph.repo_name(&binding.consumer_id);
        let provider_name = graph.provider_name(&binding.provider_id);
        let slot_short = binding.slot_id.replace("slot:", "");

        println!("  {consumer_name} --[{slot_short}]--> {provider_name}");
    }
}

fn show_bindings(graph: &EcosystemGraph, consumer: &str) -> Result<()> {
    let consumer_id = resolve_consumer_id(graph, consumer)?;
    let consumer_name = graph.repo_name(&consumer_id);

    let bindings = graph.slots.bindings_for_consumer(&consumer_id);
    if bindings.is_empty() {
        println!("No bindings for {consumer_name}");
        return Ok(());
    }

    println!("Bindings for {consumer_name}:");
    for binding in bindings {
        let provider_name = graph.provider_name(&binding.provider_id);
        let slot_short = binding.slot_id.replace("slot:", "");

        println!("  {} -> {} ({:?})", slot_short, provider_name, binding.mode);
    }
    Ok(())
}

/// Split a comma-separated list of capabilities
fn parse_capabilities(list: Option<&str>) -> Vec<String> {
    list.map(|c| c.split(',').map(|s| s.trim().to_string()).collect())
        .unwrap_or_default()
}

fn provider_type_name(provider_type: ProviderType) -> &'static str {
    match provider_type {
        ProviderType::Local => "local",
        ProviderType::Ecosystem => "ecosystem",
        ProviderType::External => "external",
        ProviderType::Stub => "stub",
    }
}

fn fallback_suffix(provider: &Provider) -> &'static str {
    if provider.is_fallback {
        " [fallback]"
    } else {
        ""
    }
}

/// Find a slot's ID: a `slot:` ID must match exactly, and anything else is
/// tried as a name, then as the end of an ID.
fn resolve_slot_id(graph: &EcosystemGraph, slot_ref: &str) -> Result<String> {
    let mut slots = graph.slots.slots.iter();
    let found = if slot_ref.starts_with("slot:") {
        slots.find(|s| s.id == slot_ref)
    } else {
        slots.find(|s| {
            s.name == slot_ref
                || s.id.ends_with(&format!(".{slot_ref}"))
                || s.id == format!("slot:{slot_ref}")
        })
    };
    found
        .map(|s| s.id.clone())
        .ok_or_else(|| anyhow!("Slot not found: {slot_ref}"))
}

/// Find a provider's ID by name. A `provider:` ID is returned unchecked.
fn resolve_provider_id(graph: &EcosystemGraph, name_or_id: &str) -> Result<String> {
    if name_or_id.starts_with("provider:") {
        return Ok(name_or_id.to_string());
    }
    graph
        .slots
        .providers
        .iter()
        .find(|p| p.name == name_or_id)
        .map(|p| p.id.clone())
        .ok_or_else(|| anyhow!("Provider not found: {name_or_id}"))
}

fn resolve_consumer_id(graph: &EcosystemGraph, consumer: &str) -> Result<String> {
    find_repo_id(graph, consumer).ok_or_else(|| anyhow!("Consumer repo not found: {consumer}"))
}

fn find_repo_id(graph: &EcosystemGraph, name_or_id: &str) -> Option<String> {
    graph
        .repos()
        .iter()
        .find(|r| r.name == name_or_id || r.id == name_or_id)
        .map(|r| r.id.clone())
}

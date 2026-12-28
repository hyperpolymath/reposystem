// SPDX-License-Identifier: MPL-2.0
// SPDX-FileCopyrightText: 2025 Jonathan D.A. Jewell
//! Graph data structures and algorithms for the ecosystem graph

use crate::types::{
    AspectStore, AuditStore, ChangeOp, Edge, ExternalSeam, GraphStore, Group, PlanStore,
    RelationType, Repo, Scenario, SlotStore,
};
use crate::verisimdb::VeriSimDbClient;
use anyhow::{Context, Result};
use petgraph::graph::{DiGraph, NodeIndex};
use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::fs;
use std::path::Path;

/// The ecosystem graph with petgraph backing for algorithms
pub struct EcosystemGraph {
    /// The underlying directed graph
    graph: DiGraph<String, String>,
    /// Map from repo ID to node index
    node_indices: HashMap<String, NodeIndex>,
    /// The graph store (repos, components, groups, edges)
    pub store: GraphStore,
    /// Aspect definitions and annotations
    pub aspects: AspectStore,
    /// Slot/provider registry
    pub slots: SlotStore,
    /// Plan store
    pub plans: PlanStore,
    /// Audit log store
    pub audit: AuditStore,
}

impl Default for EcosystemGraph {
    fn default() -> Self {
        Self::new()
    }
}

impl EcosystemGraph {
    /// Create a new empty ecosystem graph
    #[must_use]
    pub fn new() -> Self {
        Self {
            graph: DiGraph::new(),
            node_indices: HashMap::new(),
            store: GraphStore::default(),
            aspects: AspectStore::default(),
            slots: SlotStore::default(),
            plans: PlanStore::default(),
            audit: AuditStore::default(),
        }
    }

    /// Load graph via the legacy/custom `VeriSimDB` client, falling back to flat
    /// JSON files.
    ///
    /// The `VeriSimDB` path uses reposystem's own collection/snapshot routes
    /// (`src/verisimdb.rs`), not the current upstream Octad API, so the stored
    /// documents are plain store snapshots rather than octads.
    ///
    /// For each of the five stores the load priority is:
    /// 1. `VeriSimDB` snapshot (`VERISIMDB_URL` env var; default `http://localhost:8080`)
    /// 2. JSON file in `dir` (graph.json, aspects.json, slots.json, plans.json, audit.json)
    /// 3. Default empty store
    ///
    /// This allows a fresh node to pick up state from `VeriSimDB` without needing
    /// the flat files to be present, while remaining backward-compatible when
    /// `VeriSimDB` is unavailable.
    ///
    /// # Errors
    /// Returns an error if a data file exists but cannot be read or parsed.
    pub fn load(dir: &Path) -> Result<Self> {
        let vdb = VeriSimDbClient::new();

        let graph_path = dir.join("graph.json");
        let aspects_path = dir.join("aspects.json");
        let slots_path = dir.join("slots.json");
        let plans_path = dir.join("plans.json");
        let audit_path = dir.join("audit.json");

        // ── GraphStore ─────────────────────────────────────────────────────
        let store: GraphStore = vdb.load_graph().unwrap_or(None).map_or_else(
            || {
                if graph_path.exists() {
                    let content = fs::read_to_string(&graph_path)
                        .with_context(|| format!("Failed to read {}", graph_path.display()))?;
                    serde_json::from_str(&content)
                        .with_context(|| format!("Failed to parse {}", graph_path.display()))
                } else {
                    Ok(GraphStore::default())
                }
            },
            Ok,
        )?;

        // ── AspectStore ────────────────────────────────────────────────────
        let aspects: AspectStore = vdb.load_aspects().unwrap_or(None).map_or_else(
            || {
                if aspects_path.exists() {
                    let content = fs::read_to_string(&aspects_path)
                        .with_context(|| format!("Failed to read {}", aspects_path.display()))?;
                    serde_json::from_str(&content)
                        .with_context(|| format!("Failed to parse {}", aspects_path.display()))
                } else {
                    Ok(AspectStore::default())
                }
            },
            Ok,
        )?;

        // ── SlotStore ──────────────────────────────────────────────────────
        let slots: SlotStore = vdb.load_slots().unwrap_or(None).map_or_else(
            || {
                if slots_path.exists() {
                    let content = fs::read_to_string(&slots_path)
                        .with_context(|| format!("Failed to read {}", slots_path.display()))?;
                    serde_json::from_str(&content)
                        .with_context(|| format!("Failed to parse {}", slots_path.display()))
                } else {
                    Ok(SlotStore::default())
                }
            },
            Ok,
        )?;

        // ── PlanStore ──────────────────────────────────────────────────────
        let plans: PlanStore = vdb.load_plans().unwrap_or(None).map_or_else(
            || {
                if plans_path.exists() {
                    let content = fs::read_to_string(&plans_path)
                        .with_context(|| format!("Failed to read {}", plans_path.display()))?;
                    serde_json::from_str(&content)
                        .with_context(|| format!("Failed to parse {}", plans_path.display()))
                } else {
                    Ok(PlanStore::default())
                }
            },
            Ok,
        )?;

        // ── AuditStore ─────────────────────────────────────────────────────
        let audit: AuditStore = vdb.load_audit().unwrap_or(None).map_or_else(
            || {
                if audit_path.exists() {
                    let content = fs::read_to_string(&audit_path)
                        .with_context(|| format!("Failed to read {}", audit_path.display()))?;
                    serde_json::from_str(&content)
                        .with_context(|| format!("Failed to parse {}", audit_path.display()))
                } else {
                    Ok(AuditStore::default())
                }
            },
            Ok,
        )?;

        let mut ecosystem = Self {
            graph: DiGraph::new(),
            node_indices: HashMap::new(),
            store,
            aspects,
            slots,
            plans,
            audit,
        };

        // Build petgraph from store
        ecosystem.rebuild_graph();

        Ok(ecosystem)
    }

    /// Save graph to a directory and mirror it to `VeriSimDB`.
    ///
    /// Flat JSON files in `dir` are written first (authoritative on-disk copy).
    /// `VeriSimDB` is then updated with the same data through the legacy/custom
    /// client (custom collection routes, not the current Octad API).  `VeriSimDB`
    /// failures are logged as warnings — they do not cause `save()` to return
    /// `Err`.
    ///
    /// # Errors
    /// Returns an error if the directory or a data file cannot be written.
    pub fn save(&self, dir: &Path) -> Result<()> {
        fs::create_dir_all(dir)
            .with_context(|| format!("Failed to create directory {}", dir.display()))?;

        let graph_path = dir.join("graph.json");
        let aspects_path = dir.join("aspects.json");
        let slots_path = dir.join("slots.json");
        let plans_path = dir.join("plans.json");
        let audit_path = dir.join("audit.json");

        let graph_json =
            serde_json::to_string_pretty(&self.store).context("Failed to serialize graph")?;
        fs::write(&graph_path, graph_json)
            .with_context(|| format!("Failed to write {}", graph_path.display()))?;

        let aspects_json =
            serde_json::to_string_pretty(&self.aspects).context("Failed to serialize aspects")?;
        fs::write(&aspects_path, aspects_json)
            .with_context(|| format!("Failed to write {}", aspects_path.display()))?;

        let slots_json =
            serde_json::to_string_pretty(&self.slots).context("Failed to serialize slots")?;
        fs::write(&slots_path, slots_json)
            .with_context(|| format!("Failed to write {}", slots_path.display()))?;

        let plans_json =
            serde_json::to_string_pretty(&self.plans).context("Failed to serialize plans")?;
        fs::write(&plans_path, plans_json)
            .with_context(|| format!("Failed to write {}", plans_path.display()))?;

        let audit_json =
            serde_json::to_string_pretty(&self.audit).context("Failed to serialize audit log")?;
        fs::write(&audit_path, audit_json)
            .with_context(|| format!("Failed to write {}", audit_path.display()))?;

        // Mirror all five stores to VeriSimDB (warnings-only on failure).
        let vdb = VeriSimDbClient::new();
        vdb.save_all(
            &self.store,
            &self.aspects,
            &self.slots,
            &self.plans,
            &self.audit,
        );

        Ok(())
    }

    /// Rebuild the petgraph from the store
    fn rebuild_graph(&mut self) {
        self.graph.clear();
        self.node_indices.clear();

        // Add all repos as nodes
        for repo in &self.store.repos {
            let idx = self.graph.add_node(repo.id.clone());
            self.node_indices.insert(repo.id.clone(), idx);
        }

        // Add all external seams as nodes (sinks: aerie/ambientops/…)
        for seam in &self.store.seams {
            let idx = self.graph.add_node(seam.id.clone());
            self.node_indices.insert(seam.id.clone(), idx);
        }

        // Add all edges
        for edge in &self.store.edges {
            if let (Some(&from_idx), Some(&to_idx)) = (
                self.node_indices.get(&edge.from),
                self.node_indices.get(&edge.to),
            ) {
                self.graph.add_edge(from_idx, to_idx, edge.id.clone());
            }
        }
    }

    /// Add a repository to the graph
    pub fn add_repo(&mut self, repo: Repo) {
        if self.node_indices.contains_key(&repo.id) {
            // Update existing repo
            if let Some(existing) = self.store.repos.iter_mut().find(|r| r.id == repo.id) {
                *existing = repo;
            }
        } else {
            // Add new repo
            let idx = self.graph.add_node(repo.id.clone());
            self.node_indices.insert(repo.id.clone(), idx);
            self.store.repos.push(repo);
        }
    }

    /// Add an edge to the graph
    ///
    /// # Errors
    /// Returns an error if either end is unknown, or if the edge leaves an external
    /// seam or reaches one by anything but a `refers-to` relation.
    pub fn add_edge(&mut self, edge: Edge) -> Result<()> {
        // Seam invariant: external seams are edge sinks, never sources, and may
        // only be reached via a `refers-to` relation.
        if Self::is_seam_id(&edge.from) {
            anyhow::bail!("external seam {} cannot be an edge source", edge.from);
        }
        if Self::is_seam_id(&edge.to) && edge.rel != RelationType::RefersTo {
            anyhow::bail!(
                "edges targeting external seam {} must use rel=refers-to",
                edge.to
            );
        }

        // Verify both endpoints exist
        let from_idx = self
            .node_indices
            .get(&edge.from)
            .ok_or_else(|| anyhow::anyhow!("Source node not found: {}", edge.from))?;
        let to_idx = self
            .node_indices
            .get(&edge.to)
            .ok_or_else(|| anyhow::anyhow!("Target node not found: {}", edge.to))?;

        // Check if edge already exists
        if self.store.edges.iter().any(|e| e.id == edge.id) {
            return Ok(()); // Idempotent
        }

        self.graph.add_edge(*from_idx, *to_idx, edge.id.clone());
        self.store.edges.push(edge);

        Ok(())
    }

    /// Add a group
    pub fn add_group(&mut self, group: Group) {
        if let Some(existing) = self.store.groups.iter_mut().find(|g| g.id == group.id) {
            *existing = group;
        } else {
            self.store.groups.push(group);
        }
    }

    /// True if an ID refers to an external seam node.
    #[must_use]
    pub fn is_seam_id(id: &str) -> bool {
        id.starts_with("seam:")
    }

    /// Add (or update) an external seam node (aerie/ambientops/…).
    pub fn add_seam(&mut self, seam: ExternalSeam) {
        if self.node_indices.contains_key(&seam.id) {
            if let Some(existing) = self.store.seams.iter_mut().find(|s| s.id == seam.id) {
                *existing = seam;
            }
        } else {
            let idx = self.graph.add_node(seam.id.clone());
            self.node_indices.insert(seam.id.clone(), idx);
            self.store.seams.push(seam);
        }
    }

    /// Get all external seams
    #[must_use]
    pub fn seams(&self) -> &[ExternalSeam] {
        &self.store.seams
    }

    /// Get a repo by ID
    #[must_use]
    pub fn get_repo(&self, id: &str) -> Option<&Repo> {
        self.store.repos.iter().find(|r| r.id == id)
    }

    /// Name of a repo, or its ID if the graph does not have it
    #[must_use]
    pub fn repo_name<'a>(&'a self, id: &'a str) -> &'a str {
        self.get_repo(id).map_or(id, |r| r.name.as_str())
    }

    /// Name of a provider, or its ID if the graph does not have it
    #[must_use]
    pub fn provider_name<'a>(&'a self, id: &'a str) -> &'a str {
        let mut providers = self.slots.providers.iter();
        providers
            .find(|p| p.id == id)
            .map_or(id, |p| p.name.as_str())
    }

    /// Name of an aspect, or its ID if the graph does not have it
    #[must_use]
    pub fn aspect_name<'a>(&'a self, id: &'a str) -> &'a str {
        let mut aspects = self.aspects.aspects.iter();
        aspects.find(|a| a.id == id).map_or(id, |a| a.name.as_str())
    }

    /// Get all repos
    #[must_use]
    pub fn repos(&self) -> &[Repo] {
        &self.store.repos
    }

    /// Get all edges
    #[must_use]
    pub fn edges(&self) -> &[Edge] {
        &self.store.edges
    }

    /// Get all groups
    #[must_use]
    pub fn groups(&self) -> &[Group] {
        &self.store.groups
    }

    /// Get edges from a specific node
    #[must_use]
    pub fn edges_from(&self, repo_id: &str) -> Vec<&Edge> {
        self.store
            .edges
            .iter()
            .filter(|e| e.from == repo_id)
            .collect()
    }

    /// Get edges to a specific node
    #[must_use]
    pub fn edges_to(&self, repo_id: &str) -> Vec<&Edge> {
        self.store
            .edges
            .iter()
            .filter(|e| e.to == repo_id)
            .collect()
    }

    /// Get node count
    #[must_use]
    pub fn node_count(&self) -> usize {
        self.store.repos.len()
    }

    /// Get edge count
    #[must_use]
    pub fn edge_count(&self) -> usize {
        self.store.edges.len()
    }

    /// Check if the graph is empty
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.store.repos.is_empty()
    }

    /// Find repos in a group
    #[must_use]
    pub fn repos_in_group(&self, group_id: &str) -> Vec<&Repo> {
        let group = self.store.groups.iter().find(|g| g.id == group_id);
        match group {
            Some(g) => self
                .store
                .repos
                .iter()
                .filter(|r| g.members.contains(&r.id))
                .collect(),
            None => vec![],
        }
    }

    /// The scenario with this name or ID.
    ///
    /// # Errors
    /// Returns an error if there is none.
    pub fn find_scenario(&self, name_or_id: &str) -> Result<&Scenario> {
        self.store
            .scenarios
            .iter()
            .find(|s| s.id == name_or_id || s.name == name_or_id)
            .ok_or_else(|| anyhow::anyhow!("Scenario not found: {name_or_id}"))
    }

    /// The graph as it would be under a scenario. The stored graph is not
    /// changed.
    ///
    /// # Errors
    /// As for [`Self::project`].
    pub fn with_scenario(&self, name_or_id: &str) -> Result<Self> {
        Ok(self.project(name_or_id)?.0)
    }

    /// The changes that would bring this graph to a scenario, in order, each
    /// with the change that undoes it.
    ///
    /// # Errors
    /// As for [`Self::project`].
    pub fn changes_for_scenario(&self, name_or_id: &str) -> Result<Vec<(ChangeOp, ChangeOp)>> {
        Ok(self.project(name_or_id)?.1)
    }

    /// Apply a scenario to a copy of this graph: the operations of its bases,
    /// outermost first, then its own.
    ///
    /// An operation says how the graph should be, so one that is already in
    /// effect is skipped. That way a scenario that has been applied, in whole or
    /// as a base, still works.
    ///
    /// # Errors
    /// Returns an error if the scenario or a base is missing, the bases form a
    /// loop, or an operation needs a repo or group that no longer exists.
    fn project(&self, name_or_id: &str) -> Result<(Self, Vec<(ChangeOp, ChangeOp)>)> {
        let mut graph = self.working_copy();
        let mut changes = Vec::new();
        for (scenario_id, op) in self.scenario_ops(name_or_id)? {
            if graph.in_effect(op) {
                continue;
            }
            let undo = graph
                .undo_of(op)
                .and_then(|undo| graph.apply_op(op).map(|()| undo))
                .with_context(|| format!("Cannot apply {scenario_id}"))?;
            changes.push((op.clone(), undo));
        }
        Ok((graph, changes))
    }

    /// A copy of all stores that can be changed freely.
    fn working_copy(&self) -> Self {
        let mut graph = Self {
            store: self.store.clone(),
            aspects: self.aspects.clone(),
            slots: self.slots.clone(),
            plans: self.plans.clone(),
            audit: self.audit.clone(),
            ..Self::new()
        };
        graph.rebuild_graph();
        graph
    }

    /// Operations of a scenario with their scenario IDs: outermost base first.
    fn scenario_ops(&self, name_or_id: &str) -> Result<Vec<(&str, &ChangeOp)>> {
        let mut scenario = self.find_scenario(name_or_id)?;
        let mut chain = vec![scenario];
        while let Some(base) = &scenario.base {
            scenario = self.find_scenario(base)?;
            if chain.iter().any(|s| s.id == scenario.id) {
                anyhow::bail!("Scenario {} is its own base", scenario.id);
            }
            chain.push(scenario);
        }
        Ok(chain
            .iter()
            .rev()
            .flat_map(|s| {
                let changesets = self.store.changesets.iter();
                changesets
                    .filter(|c| c.scenario_id == s.id)
                    .flat_map(|c| c.ops.iter().map(|op| (s.id.as_str(), op)))
            })
            .collect())
    }

    /// Whether an operation would change nothing.
    fn in_effect(&self, op: &ChangeOp) -> bool {
        let has_edge = |id: &str| self.store.edges.iter().any(|e| e.id == id);
        let annotation = |id: &str| self.aspects.annotations.iter().find(|a| a.id == id);
        match op {
            ChangeOp::AddEdge { edge } => has_edge(&edge.id),
            ChangeOp::RemoveEdge { edge_id } => !has_edge(edge_id),
            ChangeOp::AddAnnotation { annotation: new } => {
                annotation(&new.id).is_some_and(|old| same(old, new))
            }
            ChangeOp::RemoveAnnotation { annotation_id } => annotation(annotation_id).is_none(),
            ChangeOp::SetGroupMembership { group_id, members } => self
                .store
                .groups
                .iter()
                .any(|g| g.id == *group_id && g.members == *members),
        }
    }

    /// The operation that would restore the current state after `op`.
    fn undo_of(&self, op: &ChangeOp) -> Result<ChangeOp> {
        let annotation = |id: &str| self.aspects.annotations.iter().find(|a| a.id == id);
        Ok(match op {
            ChangeOp::AddEdge { edge } => ChangeOp::RemoveEdge {
                edge_id: edge.id.clone(),
            },
            ChangeOp::RemoveEdge { edge_id } => ChangeOp::AddEdge {
                edge: self
                    .store
                    .edges
                    .iter()
                    .find(|e| e.id == *edge_id)
                    .cloned()
                    .ok_or_else(|| anyhow::anyhow!("Edge not found: {edge_id}"))?,
            },
            ChangeOp::AddAnnotation { annotation: new } => match annotation(&new.id) {
                Some(old) => ChangeOp::AddAnnotation {
                    annotation: old.clone(),
                },
                None => ChangeOp::RemoveAnnotation {
                    annotation_id: new.id.clone(),
                },
            },
            ChangeOp::RemoveAnnotation { annotation_id } => ChangeOp::AddAnnotation {
                annotation: annotation(annotation_id)
                    .cloned()
                    .ok_or_else(|| anyhow::anyhow!("Annotation not found: {annotation_id}"))?,
            },
            ChangeOp::SetGroupMembership { group_id, .. } => ChangeOp::SetGroupMembership {
                group_id: group_id.clone(),
                members: self
                    .store
                    .groups
                    .iter()
                    .find(|g| g.id == *group_id)
                    .map(|g| g.members.clone())
                    .ok_or_else(|| anyhow::anyhow!("Group not found: {group_id}"))?,
            },
        })
    }

    /// Make a planned change, if the graph is still as it was when planning.
    ///
    /// # Errors
    /// Returns an error, and changes nothing, if the change is already in
    /// effect or `undo` would no longer restore the current state.
    pub(crate) fn apply_planned(&mut self, change: &ChangeOp, undo: &ChangeOp) -> Result<()> {
        if self.in_effect(change) || !same(&self.undo_of(change)?, undo) {
            anyhow::bail!("The graph has changed since this was planned; create a new plan");
        }
        self.apply_op(change)
    }

    /// Apply one scenario operation to this graph.
    fn apply_op(&mut self, op: &ChangeOp) -> Result<()> {
        match op {
            ChangeOp::AddEdge { edge } => self.add_edge(edge.clone())?,
            ChangeOp::RemoveEdge { edge_id } => {
                let before = self.store.edges.len();
                self.store.edges.retain(|e| e.id != *edge_id);
                if self.store.edges.len() == before {
                    anyhow::bail!("Edge not found: {edge_id}");
                }
                self.rebuild_graph();
            }
            ChangeOp::AddAnnotation { annotation } => {
                let annotations = &mut self.aspects.annotations;
                annotations.retain(|a| a.id != annotation.id);
                annotations.push(annotation.clone());
            }
            ChangeOp::RemoveAnnotation { annotation_id } => {
                self.aspects.annotations.retain(|a| a.id != *annotation_id);
            }
            ChangeOp::SetGroupMembership { group_id, members } => {
                self.store
                    .groups
                    .iter_mut()
                    .find(|g| g.id == *group_id)
                    .ok_or_else(|| anyhow::anyhow!("Group not found: {group_id}"))?
                    .members
                    .clone_from(members);
            }
        }
        Ok(())
    }

    /// Resolve an aspect given by name, display name or ID to its ID.
    ///
    /// # Errors
    /// Returns an error naming the valid aspects if there is no match.
    pub fn resolve_aspect(&self, aspect: &str) -> Result<String> {
        let wanted = aspect.to_lowercase();
        let id = format!("aspect:{wanted}");
        self.aspects
            .aspects
            .iter()
            .find(|a| a.id == id || a.id == wanted || a.name.to_lowercase() == wanted)
            .map(|a| a.id.clone())
            .ok_or_else(|| {
                let valid: Vec<_> = self
                    .aspects
                    .aspects
                    .iter()
                    .map(|a| a.id.trim_start_matches("aspect:"))
                    .collect();
                anyhow::anyhow!("Unknown aspect: {aspect}. Valid: {}", valid.join(", "))
            })
    }

    /// The part of the graph annotated with one aspect.
    ///
    /// Keeps annotated repos, annotated edges with both their endpoints, and
    /// every edge between two kept nodes. Groups, components, providers,
    /// bindings and annotations are cut down to match, so the result never
    /// refers to a repo it does not contain. Scenarios, change sets, plans and
    /// the audit log describe the whole graph and are left out.
    ///
    /// # Errors
    /// Returns an error if the aspect is unknown.
    pub fn filter_by_aspect(&self, aspect: &str) -> Result<Self> {
        let aspect_id = self.resolve_aspect(aspect)?;
        let mut annotations = self.aspects.annotations.clone();
        annotations.retain(|a| a.aspect_id == aspect_id);

        let targets: HashSet<&str> = annotations.iter().map(|a| a.target.as_str()).collect();
        let mut keep = targets.clone();
        for edge in &self.store.edges {
            if targets.contains(edge.id.as_str()) {
                keep.insert(&edge.from);
                keep.insert(&edge.to);
            }
        }

        let mut store = self.store.clone();
        store.repos.retain(|r| keep.contains(r.id.as_str()));
        store.seams.retain(|s| keep.contains(s.id.as_str()));
        store
            .edges
            .retain(|e| keep.contains(e.from.as_str()) && keep.contains(e.to.as_str()));
        store
            .components
            .retain(|c| keep.contains(c.repo_id.as_str()));
        for group in &mut store.groups {
            group.members.retain(|m| keep.contains(m.as_str()));
        }
        store.groups.retain(|g| !g.members.is_empty());
        store.scenarios.clear();
        store.changesets.clear();

        let mut slots = self.slots.clone();
        slots.providers.retain(|p| {
            p.repo_id
                .as_deref()
                .is_some_and(|repo_id| keep.contains(repo_id))
        });
        let provider_ids: HashSet<String> = slots.providers.iter().map(|p| p.id.clone()).collect();
        slots.bindings.retain(|b| {
            keep.contains(b.consumer_id.as_str()) && provider_ids.contains(&b.provider_id)
        });
        let slot_ids: HashSet<String> = slots.providers.iter().map(|p| p.slot_id.clone()).collect();
        slots.slots.retain(|s| slot_ids.contains(&s.id));

        let mut aspects = self.aspects.clone();
        aspects.annotations = annotations;

        let mut filtered = Self {
            store,
            aspects,
            slots,
            ..Self::new()
        };
        filtered.rebuild_graph();
        Ok(filtered)
    }

    /// Export the graph store to YAML (same content as [`Self::to_json`]).
    ///
    /// # Errors
    /// Returns an error if serialization fails.
    pub fn to_yaml(&self) -> Result<String> {
        serde_norway::to_string(&self.store).context("Failed to serialize graph to YAML")
    }

    /// Export the graph store to TOML (same content as [`Self::to_json`];
    /// unset optional fields are omitted because TOML has no null).
    ///
    /// # Errors
    /// Returns an error if serialization fails.
    pub fn to_toml(&self) -> Result<String> {
        toml::to_string_pretty(&self.store).context("Failed to serialize graph to TOML")
    }

    /// Export to DOT format for Graphviz
    #[must_use]
    pub fn to_dot(&self) -> String {
        let mut dot = String::from("digraph ecosystem {\n");
        dot.push_str("  rankdir=LR;\n");
        dot.push_str("  node [shape=box, style=rounded];\n\n");

        // Add nodes
        for repo in &self.store.repos {
            let label = format!("{}\\n{}", repo.name, repo.forge.code());
            let _ = writeln!(dot, "  \"{}\" [label=\"{}\"];", repo.id, label);
        }

        dot.push('\n');

        // Add edges
        for edge in &self.store.edges {
            let label = edge.label.as_deref().unwrap_or("");
            let _ = writeln!(
                dot,
                "  \"{}\" -> \"{}\" [label=\"{}\"];",
                edge.from, edge.to, label
            );
        }

        // Add subgraphs for groups
        for group in &self.store.groups {
            let _ = writeln!(
                dot,
                "\n  subgraph cluster_{} {{",
                group.id.replace(':', "_")
            );
            let _ = writeln!(dot, "    label=\"{}\";", group.name);
            dot.push_str("    style=dashed;\n");
            for member in &group.members {
                let _ = writeln!(dot, "    \"{member}\";");
            }
            dot.push_str("  }\n");
        }

        // Add external seams as dashed note nodes (aerie/ambientops/…)
        if !self.store.seams.is_empty() {
            dot.push_str("\n  // External seams (sinks)\n");
            for seam in &self.store.seams {
                let label = format!("{}\\n[{}]", seam.name, seam.system);
                let _ = writeln!(
                    dot,
                    "  \"{}\" [label=\"{}\", shape=note, style=dashed, color=gray40, fontcolor=gray40];",
                    seam.id, label
                );
            }
        }

        self.write_slots_dot(&mut dot);

        dot.push_str("}\n");
        dot
    }

    /// The slots, their providers and their bindings, as DOT
    fn write_slots_dot(&self, dot: &mut String) {
        // Add slots as diamond nodes
        if !self.slots.slots.is_empty() {
            dot.push_str("\n  // Slots (diamond nodes)\n");
            for slot in &self.slots.slots {
                let label = format!("{}\\n[{}]", slot.name, slot.category);
                let _ = writeln!(
                    dot,
                    "  \"{}\" [label=\"{}\", shape=diamond, style=filled, fillcolor=lightyellow];",
                    slot.id, label
                );
            }
        }

        // Add providers as hexagon nodes
        if !self.slots.providers.is_empty() {
            dot.push_str("\n  // Providers (hexagon nodes)\n");
            for provider in &self.slots.providers {
                let type_str = match provider.provider_type {
                    crate::types::ProviderType::Local => "local",
                    crate::types::ProviderType::Ecosystem => "eco",
                    crate::types::ProviderType::External => "ext",
                    crate::types::ProviderType::Stub => "stub",
                };
                let label = format!("{}\\n({})", provider.name, type_str);
                let fillcolor = if provider.is_fallback {
                    "lightgray"
                } else {
                    "lightblue"
                };
                let _ = writeln!(
                    dot,
                    "  \"{}\" [label=\"{}\", shape=hexagon, style=filled, fillcolor={}];",
                    provider.id, label, fillcolor
                );
                // Edge from provider to slot it satisfies
                let _ = writeln!(
                    dot,
                    "  \"{}\" -> \"{}\" [style=dotted, arrowhead=none, label=\"satisfies\"];",
                    provider.id, provider.slot_id
                );
                // Edge from provider to repo if local
                if let Some(ref repo_id) = provider.repo_id {
                    let _ = writeln!(
                        dot,
                        "  \"{}\" -> \"{}\" [style=dashed, label=\"impl\"];",
                        provider.id, repo_id
                    );
                }
            }
        }

        // Add bindings as edges from consumers to providers
        if !self.slots.bindings.is_empty() {
            dot.push_str("\n  // Slot bindings (consumer -> provider)\n");
            for binding in &self.slots.bindings {
                let mode_str = match binding.mode {
                    crate::types::BindingMode::Manual => "manual",
                    crate::types::BindingMode::Auto => "auto",
                    crate::types::BindingMode::Scenario => "scenario",
                    crate::types::BindingMode::Default => "default",
                };
                let _ = writeln!(
                    dot,
                    "  \"{}\" -> \"{}\" [style=bold, color=darkgreen, label=\"uses ({})\"];",
                    binding.consumer_id, binding.provider_id, mode_str
                );
            }
        }
    }

    /// Export to JSON
    ///
    /// # Errors
    /// Returns an error if the graph cannot be serialized.
    pub fn to_json(&self) -> Result<String> {
        serde_json::to_string_pretty(&self.store).context("Failed to serialize graph to JSON")
    }

    /// Export the whole estate as a single unified interchange envelope.
    ///
    /// This is the one artifact every front-end (web, GUI, TUI, exporters)
    /// consumes — a strict superset of the `GraphStore` that also carries
    /// estates, external seams, aspects, slots/providers/bindings and plans.
    /// One serializer, many transports.
    ///
    /// # Errors
    /// Returns an error if the export cannot be serialized.
    pub fn to_estate_export(&self) -> Result<String> {
        let estate_id = self
            .store
            .estate
            .clone()
            .unwrap_or_else(crate::types::default_estate);
        let current = self
            .store
            .estates
            .iter()
            .find(|e| e.id == estate_id)
            .or_else(|| self.store.estates.first());

        let value = serde_json::json!({
            "schema": "reposystem/estate-export@1",
            "estate": current,
            "estates": self.store.estates,
            "repos": self.store.repos,
            "components": self.store.components,
            "seams": self.store.seams,
            "groups": self.store.groups,
            "edges": self.store.edges,
            "scenarios": self.store.scenarios,
            "aspects": self.aspects.aspects,
            "annotations": self.aspects.annotations,
            "slots": self.slots.slots,
            "providers": self.slots.providers,
            "bindings": self.slots.bindings,
            "plans": self.plans.plans,
        });

        serde_json::to_string_pretty(&value).context("Failed to serialize estate export")
    }
}

/// Whether two values are the same as stored.
fn same<T: serde::Serialize>(a: &T, b: &T) -> bool {
    match (serde_json::to_value(a), serde_json::to_value(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{Channel, EdgeMeta, Forge, ImportMeta, RelationType, Visibility};
    use chrono::Utc;

    fn make_test_repo(name: &str) -> Repo {
        Repo {
            kind: "Repo".into(),
            id: format!("repo:gh:test/{name}"),
            forge: Forge::GitHub,
            owner: "test".into(),
            name: name.into(),
            default_branch: "main".into(),
            visibility: Visibility::Public,
            tags: vec![],
            estate: "estate:hyperpolymath".into(),
            metadata: HashMap::new(),
            imports: ImportMeta {
                source: "test".into(),
                path_hint: None,
                imported_at: Utc::now(),
            },
            local_path: None,
        }
    }

    #[test]
    fn test_add_repo() {
        let mut graph = EcosystemGraph::new();
        let repo = make_test_repo("example");

        graph.add_repo(repo.clone());

        assert_eq!(graph.node_count(), 1);
        assert!(graph.get_repo(&repo.id).is_some());
    }

    #[test]
    fn test_add_edge() {
        let mut graph = EcosystemGraph::new();
        let repo_a = make_test_repo("a");
        let repo_b = make_test_repo("b");

        graph.add_repo(repo_a.clone());
        graph.add_repo(repo_b.clone());

        let edge = Edge {
            kind: "Edge".into(),
            id: "edge:test123".into(),
            from: repo_a.id.clone(),
            to: repo_b.id.clone(),
            rel: RelationType::Uses,
            channel: Channel::Artifact,
            label: Some("test dep".into()),
            evidence: vec![],
            meta: EdgeMeta {
                created_by: "test".into(),
                created_at: Utc::now(),
            },
        };

        graph.add_edge(edge).unwrap();

        assert_eq!(graph.edge_count(), 1);
        assert_eq!(graph.edges_from(&repo_a.id).len(), 1);
        assert_eq!(graph.edges_to(&repo_b.id).len(), 1);
    }

    #[test]
    fn test_to_dot() {
        let mut graph = EcosystemGraph::new();
        graph.add_repo(make_test_repo("example"));

        let dot = graph.to_dot();

        assert!(dot.contains("digraph ecosystem"));
        assert!(dot.contains("example"));
    }

    #[test]
    fn test_save_load_fidelity() {
        use crate::types::{AnnotationSource, AspectAnnotation, Evidence, Polarity};

        // Create a graph with repos, edges, groups, and annotations
        let mut graph = EcosystemGraph::new();

        // Add repos
        let repo_a = make_test_repo("alpha");
        let repo_b = make_test_repo("beta");
        let repo_c = make_test_repo("gamma");
        graph.add_repo(repo_a.clone());
        graph.add_repo(repo_b.clone());
        graph.add_repo(repo_c.clone());

        // Add edge
        let edge = Edge {
            kind: "Edge".into(),
            id: "edge:fidelity-test".into(),
            from: repo_a.id.clone(),
            to: repo_b.id.clone(),
            rel: RelationType::Uses,
            channel: Channel::Api,
            label: Some("fidelity test edge".into()),
            evidence: vec![Evidence {
                evidence_type: "test".into(),
                reference: "test-ref".into(),
                excerpt: Some("test excerpt".into()),
                confidence: 0.9,
            }],
            meta: EdgeMeta {
                created_by: "test".into(),
                created_at: Utc::now(),
            },
        };
        graph.add_edge(edge).unwrap();

        // Add group
        let group = Group {
            kind: "Group".into(),
            id: "group:test-group".into(),
            name: "Test Group".into(),
            description: Some("A test group".into()),
            members: vec![repo_a.id.clone(), repo_c.id.clone()],
        };
        graph.add_group(group);

        // Add aspect annotation
        let annotation = AspectAnnotation {
            kind: "AspectAnnotation".into(),
            id: "aa:test-ann".into(),
            target: repo_b.id.clone(),
            aspect_id: "aspect:security".into(),
            weight: 2,
            polarity: Polarity::Risk,
            reason: "Test annotation reason".into(),
            evidence: vec![],
            source: AnnotationSource {
                mode: "manual".into(),
                who: "test".into(),
                when: Utc::now(),
                rule_id: None,
            },
        };
        graph.aspects.annotations.push(annotation);

        // Save to temp directory
        let temp_dir = std::env::temp_dir().join("reposystem-fidelity-test");
        std::fs::create_dir_all(&temp_dir).unwrap();
        graph.save(&temp_dir).unwrap();

        // Load back
        let loaded = EcosystemGraph::load(&temp_dir).unwrap();

        // Verify repos
        assert_eq!(loaded.store.repos.len(), 3);
        assert!(loaded.get_repo(&repo_a.id).is_some());
        assert!(loaded.get_repo(&repo_b.id).is_some());
        assert!(loaded.get_repo(&repo_c.id).is_some());

        // Verify edge
        assert_eq!(loaded.store.edges.len(), 1);
        let loaded_edge = &loaded.store.edges[0];
        assert_eq!(loaded_edge.id, "edge:fidelity-test");
        assert_eq!(loaded_edge.label, Some("fidelity test edge".into()));
        assert_eq!(loaded_edge.evidence.len(), 1);
        assert_eq!(loaded_edge.evidence[0].confidence, 0.9);

        // Verify group
        assert_eq!(loaded.store.groups.len(), 1);
        let loaded_group = &loaded.store.groups[0];
        assert_eq!(loaded_group.name, "Test Group");
        assert_eq!(loaded_group.members.len(), 2);

        // Verify annotation
        assert_eq!(loaded.aspects.annotations.len(), 1);
        let loaded_ann = &loaded.aspects.annotations[0];
        assert_eq!(loaded_ann.target, repo_b.id);
        assert_eq!(loaded_ann.weight, 2);
        assert_eq!(loaded_ann.reason, "Test annotation reason");

        // Verify petgraph structure rebuilt correctly
        assert_eq!(loaded.node_count(), 3);
        assert_eq!(loaded.edge_count(), 1);

        // Clean up
        std::fs::remove_dir_all(&temp_dir).ok();
    }
}

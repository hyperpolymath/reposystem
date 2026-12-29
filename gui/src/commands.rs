// SPDX-License-Identifier: MPL-2.0
// SPDX-FileCopyrightText: 2026 Jonathan D.A. Jewell
//
//! The commands the frontend can call, each as a function on the open graph.
//!
//! Edits stay in memory until `save_graph`. IDs come from the same functions as
//! the CLI's, so an item made here is the one the CLI would have made.

use std::path::PathBuf;

use anyhow::Context;
use chrono::Utc;
use reposystem::graph::EcosystemGraph;
use reposystem::types::{
    AnnotationSource, AspectAnnotation, BindingMode, Channel, Edge, EdgeMeta, Evidence, Group,
    Provider, Slot, SlotBinding,
};
use serde::de::DeserializeOwned;
use serde_json::{json, Value};

/// The graph being edited, and the directory it is stored in.
pub struct State {
    graph: EcosystemGraph,
    dir: PathBuf,
}

impl State {
    /// Open the graph stored in `dir`; an empty one if nothing is stored yet.
    pub fn open(dir: PathBuf) -> anyhow::Result<Self> {
        let graph = EcosystemGraph::load(&dir)
            .with_context(|| format!("Failed to load graph from {}", dir.display()))?;
        Ok(Self { graph, dir })
    }
}

/// What a command answers: its result, or a message to show.
pub type Reply = Result<Value, String>;

/// A command: it gets the open graph and the arguments from the frontend.
pub type Command = fn(&mut State, &Value) -> Reply;

/// Every command, by the name the frontend calls it by.
pub const COMMANDS: [(&str, Command); 14] = [
    ("get_graph", get_graph),
    ("reload_graph", reload_graph),
    ("save_graph", save_graph),
    ("add_edge", add_edge),
    ("remove_edge", remove_edge),
    ("create_group", create_group),
    ("add_to_group", add_to_group),
    ("remove_from_group", remove_from_group),
    ("tag_aspect", tag_aspect),
    ("remove_aspect", remove_aspect),
    ("create_slot", create_slot),
    ("create_provider", create_provider),
    ("bind_slot", bind_slot),
    ("unbind_slot", unbind_slot),
];

// =============================================================================
// Arguments
// =============================================================================

/// A string argument that must be given and not be blank.
fn required<'a>(args: &'a Value, field: &str) -> Result<&'a str, String> {
    optional(args, field).ok_or_else(|| format!("{} is required", field.replace('_', " ")))
}

/// A string argument, or `None` if it is missing or blank.
fn optional<'a>(args: &'a Value, field: &str) -> Option<&'a str> {
    let text = args[field].as_str().map(str::trim);
    text.filter(|t| !t.is_empty())
}

/// One of the values of an enum, by the name it is stored under.
fn choice<T: DeserializeOwned>(args: &Value, field: &str) -> Result<T, String> {
    let name = required(args, field)?;
    serde_json::from_value(json!(name)).map_err(|e| format!("{}: {e}", field.replace('_', " ")))
}

/// A list of strings, without the blank ones.
fn list(args: &Value, field: &str) -> Vec<String> {
    let items = args[field].as_array().into_iter().flatten();
    items
        .filter_map(|v| v.as_str().map(str::trim))
        .filter(|s| !s.is_empty())
        .map(String::from)
        .collect()
}

fn require_repo(graph: &EcosystemGraph, id: &str) -> Result<(), String> {
    match graph.get_repo(id) {
        Some(_) => Ok(()),
        None => Err(format!("Repository not found: {id}")),
    }
}

/// `Ok` if a removal took something away.
fn removed(before: usize, after: usize, what: &str, id: &str) -> Reply {
    if after < before {
        Ok(Value::Null)
    } else {
        Err(format!("{what} not found: {id}"))
    }
}

// =============================================================================
// Whole graph
// =============================================================================

fn get_graph(state: &mut State, _: &Value) -> Reply {
    let g = &state.graph;
    Ok(json!({
        "repos": g.repos(),
        "edges": g.edges(),
        "groups": g.groups(),
        "aspects": g.aspects.aspects,
        "annotations": g.aspects.annotations,
        "slots": g.slots.slots,
        "providers": g.slots.providers,
        "bindings": g.slots.bindings,
        "plans": g.plans.plans,
        "data_dir": state.dir.display().to_string(),
    }))
}

/// Read the graph from disk again, dropping any edits that were not saved.
fn reload_graph(state: &mut State, args: &Value) -> Reply {
    let fresh = State::open(state.dir.clone()).map_err(|e| format!("{e:#}"))?;
    *state = fresh;
    get_graph(state, args)
}

fn save_graph(state: &mut State, _: &Value) -> Reply {
    state.graph.save(&state.dir).map_err(|e| format!("{e:#}"))?;
    Ok(Value::Null)
}

// =============================================================================
// Edges
// =============================================================================

fn add_edge(state: &mut State, args: &Value) -> Reply {
    let (from, to) = (required(args, "from")?, required(args, "to")?);
    let label = optional(args, "label");
    let rel = choice(args, "rel")?;
    let channel = match optional(args, "channel") {
        Some(_) => choice(args, "channel")?,
        None => Channel::Unknown,
    };

    let id = Edge::generate_id(from, to, rel, channel, label);
    if state.graph.edges().iter().any(|e| e.id == id) {
        return Err("That edge already exists".into());
    }
    let edge = Edge {
        kind: "Edge".into(),
        id,
        from: from.into(),
        to: to.into(),
        rel,
        channel,
        label: label.map(String::from),
        evidence: vec![Evidence {
            evidence_type: "manual".into(),
            reference: "user-created".into(),
            excerpt: None,
            confidence: 1.0,
        }],
        meta: EdgeMeta {
            created_by: "gui".into(),
            created_at: Utc::now(),
        },
    };
    state.graph.add_edge(edge).map_err(|e| e.to_string())?;
    Ok(Value::Null)
}

fn remove_edge(state: &mut State, args: &Value) -> Reply {
    let id = required(args, "edge_id")?;
    let edges = &mut state.graph.store.edges;
    let before = edges.len();
    edges.retain(|e| e.id != id);
    removed(before, edges.len(), "Edge", id)
}

// =============================================================================
// Groups
// =============================================================================

fn create_group(state: &mut State, args: &Value) -> Reply {
    let name = required(args, "name")?;
    let id = Group::generate_id(name);
    if state.graph.groups().iter().any(|g| g.id == id) {
        return Err(format!("Group already exists: {name}"));
    }
    state.graph.add_group(Group {
        kind: "Group".into(),
        id,
        name: name.into(),
        description: optional(args, "description").map(String::from),
        members: vec![],
    });
    Ok(Value::Null)
}

fn group_mut<'a>(state: &'a mut State, args: &Value) -> Result<&'a mut Group, String> {
    let id = required(args, "group_id")?;
    let mut groups = state.graph.store.groups.iter_mut();
    groups
        .find(|g| g.id == id)
        .ok_or_else(|| format!("Group not found: {id}"))
}

fn add_to_group(state: &mut State, args: &Value) -> Reply {
    let repo_id = required(args, "repo_id")?;
    require_repo(&state.graph, repo_id)?;
    let group = group_mut(state, args)?;
    if !group.members.iter().any(|m| m == repo_id) {
        group.members.push(repo_id.into());
    }
    Ok(Value::Null)
}

fn remove_from_group(state: &mut State, args: &Value) -> Reply {
    let repo_id = required(args, "repo_id")?;
    let group = group_mut(state, args)?;
    let before = group.members.len();
    group.members.retain(|m| m != repo_id);
    removed(before, group.members.len(), "Member", repo_id)
}

// =============================================================================
// Aspects
// =============================================================================

/// Annotate a repo or edge. A second annotation with the same aspect replaces
/// the first, as in the CLI.
fn tag_aspect(state: &mut State, args: &Value) -> Reply {
    let graph = &mut state.graph;
    let target = required(args, "target")?;
    if !graph.edges().iter().any(|e| e.id == target) {
        require_repo(graph, target)?;
    }
    let aspect_id = graph
        .resolve_aspect(required(args, "aspect_id")?)
        .map_err(|e| e.to_string())?;
    let weight = args["weight"]
        .as_u64()
        .and_then(|w| u8::try_from(w).ok())
        .filter(|w| *w <= 3)
        .ok_or("weight must be 0, 1, 2 or 3")?;

    let annotation = AspectAnnotation {
        kind: "AspectAnnotation".into(),
        id: AspectAnnotation::generate_id(target, &aspect_id),
        target: target.into(),
        aspect_id,
        weight,
        polarity: choice(args, "polarity")?,
        reason: optional(args, "reason")
            .unwrap_or("Manual annotation")
            .into(),
        evidence: vec![],
        source: AnnotationSource {
            mode: "manual".into(),
            who: "gui".into(),
            when: Utc::now(),
            rule_id: None,
        },
    };
    let annotations = &mut graph.aspects.annotations;
    annotations.retain(|a| a.target != annotation.target || a.aspect_id != annotation.aspect_id);
    annotations.push(annotation);
    Ok(Value::Null)
}

fn remove_aspect(state: &mut State, args: &Value) -> Reply {
    let id = required(args, "annotation_id")?;
    let annotations = &mut state.graph.aspects.annotations;
    let before = annotations.len();
    annotations.retain(|a| a.id != id);
    removed(before, annotations.len(), "Annotation", id)
}

// =============================================================================
// Slots, providers and bindings
// =============================================================================

fn create_slot(state: &mut State, args: &Value) -> Reply {
    let (name, category) = (required(args, "name")?, required(args, "category")?);
    let id = Slot::generate_id(category, name);
    let slots = &mut state.graph.slots.slots;
    if slots.iter().any(|s| s.id == id) {
        return Err(format!("Slot already exists: {id}"));
    }
    slots.push(Slot {
        kind: "Slot".into(),
        id,
        name: name.into(),
        category: category.into(),
        description: optional(args, "description")
            .map_or_else(|| format!("{name} slot"), String::from),
        interface_version: optional(args, "interface_version").map(String::from),
        required_capabilities: list(args, "capabilities"),
    });
    Ok(Value::Null)
}

fn create_provider(state: &mut State, args: &Value) -> Reply {
    let (name, slot_id) = (required(args, "name")?, required(args, "slot_id")?);
    let repo_id = optional(args, "repo_id");
    if let Some(repo_id) = repo_id {
        require_repo(&state.graph, repo_id)?;
    }
    let slots = &mut state.graph.slots;
    if !slots.slots.iter().any(|s| s.id == slot_id) {
        return Err(format!("Slot not found: {slot_id}"));
    }
    let id = Provider::generate_id(slot_id, name);
    if slots.providers.iter().any(|p| p.id == id) {
        return Err(format!("Provider already exists: {id}"));
    }
    let priority = args["priority"].as_i64().unwrap_or(0);
    slots.providers.push(Provider {
        kind: "Provider".into(),
        id,
        name: name.into(),
        slot_id: slot_id.into(),
        provider_type: choice(args, "provider_type")?,
        repo_id: repo_id.map(String::from),
        external_uri: optional(args, "external_uri").map(String::from),
        interface_version: optional(args, "interface_version").map(String::from),
        capabilities: list(args, "capabilities"),
        priority: i32::try_from(priority).map_err(|_| "priority is out of range")?,
        is_fallback: args["is_fallback"].as_bool().unwrap_or(false),
    });
    Ok(Value::Null)
}

/// Bind a repo's use of a slot to a provider, replacing its earlier binding.
fn bind_slot(state: &mut State, args: &Value) -> Reply {
    let consumer_id = required(args, "consumer_id")?;
    let slot_id = required(args, "slot_id")?;
    let provider_id = required(args, "provider_id")?;
    require_repo(&state.graph, consumer_id)?;

    let slots = &mut state.graph.slots;
    let compat = slots.check_compatibility(slot_id, provider_id);
    if !compat.compatible {
        return Err(compat.reason);
    }
    slots
        .bindings
        .retain(|b| b.consumer_id != consumer_id || b.slot_id != slot_id);
    slots.bindings.push(SlotBinding {
        kind: "SlotBinding".into(),
        id: SlotBinding::generate_id(consumer_id, slot_id),
        consumer_id: consumer_id.into(),
        slot_id: slot_id.into(),
        provider_id: provider_id.into(),
        mode: BindingMode::Manual,
        created_at: Utc::now(),
        created_by: "gui".into(),
    });
    Ok(Value::Null)
}

fn unbind_slot(state: &mut State, args: &Value) -> Reply {
    let id = required(args, "binding_id")?;
    let bindings = &mut state.graph.slots.bindings;
    let before = bindings.len();
    bindings.retain(|b| b.id != id);
    removed(before, bindings.len(), "Binding", id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;
    use reposystem::types::{Forge, ImportMeta, Repo, Visibility};

    const A: &str = "repo:gh:acme/a";
    const B: &str = "repo:gh:acme/b";

    fn repo(name: &str) -> Repo {
        Repo {
            kind: "Repo".into(),
            id: format!("repo:gh:acme/{name}"),
            forge: Forge::GitHub,
            owner: "acme".into(),
            name: name.into(),
            default_branch: "main".into(),
            visibility: Visibility::Public,
            tags: vec![],
            estate: "estate:test".into(),
            metadata: Default::default(),
            imports: ImportMeta {
                source: "test".into(),
                path_hint: None,
                imported_at: Utc::now(),
            },
            local_path: None,
        }
    }

    /// A stored graph of the repos `a` and `b`. The directory goes when the
    /// first value is dropped.
    fn stored() -> (tempfile::TempDir, State) {
        let dir = tempfile::tempdir().unwrap();
        let mut graph = EcosystemGraph::new();
        graph.add_repo(repo("a"));
        graph.add_repo(repo("b"));
        graph.save(dir.path()).unwrap();
        let state = State::open(dir.path().into()).unwrap();
        (dir, state)
    }

    /// Call a command by name, as the frontend does.
    fn call(state: &mut State, name: &str, args: Value) -> Reply {
        let (_, command) = COMMANDS.iter().find(|(n, _)| *n == name).unwrap();
        command(state, &args)
    }

    fn ok(state: &mut State, name: &str, args: Value) {
        call(state, name, args).unwrap();
    }

    fn err(state: &mut State, name: &str, args: Value) -> String {
        call(state, name, args).unwrap_err()
    }

    fn graph(state: &mut State) -> Value {
        call(state, "get_graph", json!({})).unwrap()
    }

    #[test]
    fn an_edge_can_be_added_once_and_removed() {
        let (_dir, mut s) = stored();
        let edge = json!({"from": A, "to": B, "rel": "uses", "channel": "api", "label": " x "});
        ok(&mut s, "add_edge", edge.clone());
        assert!(err(&mut s, "add_edge", edge).contains("already exists"));

        let g = graph(&mut s);
        let id = g["edges"][0]["id"].as_str().unwrap().to_string();
        let rel = reposystem::types::RelationType::Uses;
        assert_eq!(
            id,
            Edge::generate_id(A, B, rel, Channel::Api, Some("x")),
            "the CLI's ID"
        );
        assert_eq!(g["edges"][0]["label"], "x");

        ok(&mut s, "remove_edge", json!({"edge_id": id}));
        assert_eq!(graph(&mut s)["edges"], json!([]));
        assert!(err(&mut s, "remove_edge", json!({"edge_id": id})).contains("not found"));
    }

    #[test]
    fn a_bad_edge_is_refused_with_a_reason() {
        let (_dir, mut s) = stored();
        for (args, why) in [
            (json!({"to": B, "rel": "uses"}), "from is required"),
            (
                json!({"from": "  ", "to": B, "rel": "uses"}),
                "from is required",
            ),
            (
                json!({"from": A, "to": B, "rel": "likes"}),
                "unknown variant",
            ),
            (
                json!({"from": A, "to": "repo:gone", "rel": "uses"}),
                "not found",
            ),
        ] {
            let got = err(&mut s, "add_edge", args);
            assert!(got.contains(why), "{got}");
        }
        assert_eq!(graph(&mut s)["edges"], json!([]));
    }

    #[test]
    fn a_group_gets_and_loses_members() {
        let (_dir, mut s) = stored();
        ok(&mut s, "create_group", json!({"name": "Core Team!"}));
        assert!(err(&mut s, "create_group", json!({"name": "core team"})).contains("exists"));

        let member = json!({"group_id": "group:core-team", "repo_id": A});
        ok(&mut s, "add_to_group", member.clone());
        ok(&mut s, "add_to_group", member.clone());
        assert_eq!(graph(&mut s)["groups"][0]["members"], json!([A]));

        let stranger = json!({"group_id": "group:core-team", "repo_id": "repo:gone"});
        assert!(err(&mut s, "add_to_group", stranger).contains("not found"));

        ok(&mut s, "remove_from_group", member.clone());
        assert_eq!(graph(&mut s)["groups"][0]["members"], json!([]));
        assert!(err(&mut s, "remove_from_group", member).contains("not found"));
    }

    #[test]
    fn a_second_annotation_with_the_same_aspect_replaces_the_first() {
        let (_dir, mut s) = stored();
        let tag = |weight: Value| json!({"target": A, "aspect_id": "aspect:security", "weight": weight, "polarity": "risk", "reason": "r"});
        ok(&mut s, "tag_aspect", tag(json!(1)));
        ok(&mut s, "tag_aspect", tag(json!(3)));
        let g = graph(&mut s);
        assert_eq!(g["annotations"].as_array().unwrap().len(), 1);
        assert_eq!(g["annotations"][0]["weight"], 3);

        for bad in [json!(4), json!(-1), json!(300), json!("2"), Value::Null] {
            assert!(err(&mut s, "tag_aspect", tag(bad)).contains("weight"));
        }
        let id = AspectAnnotation::generate_id(A, "aspect:security");
        ok(&mut s, "remove_aspect", json!({"annotation_id": id}));
        assert_eq!(graph(&mut s)["annotations"], json!([]));
    }

    #[test]
    fn a_slot_is_bound_to_one_compatible_provider() {
        let (_dir, mut s) = stored();
        ok(
            &mut s,
            "create_slot",
            json!({"name": "RT", "category": "Box", "capabilities": ["run", " ", "stop"]}),
        );
        let g = graph(&mut s);
        assert_eq!(g["slots"][0]["id"], "slot:box.rt");
        assert_eq!(
            g["slots"][0]["required_capabilities"],
            json!(["run", "stop"])
        );

        let provider = |name: &str, caps: Value| json!({"name": name, "slot_id": "slot:box.rt", "provider_type": "local", "capabilities": caps, "priority": 2, "is_fallback": true});
        ok(
            &mut s,
            "create_provider",
            provider("P1", json!(["run", "stop"])),
        );
        ok(
            &mut s,
            "create_provider",
            provider("P2", json!(["run", "stop"])),
        );
        ok(&mut s, "create_provider", provider("weak", json!(["run"])));
        assert!(err(&mut s, "create_provider", provider("p1", json!([]))).contains("exists"));

        let bind = |p: &str| json!({"consumer_id": A, "slot_id": "slot:box.rt", "provider_id": format!("provider:box.rt:{p}")});
        ok(&mut s, "bind_slot", bind("p1"));
        ok(&mut s, "bind_slot", bind("p2"));
        assert!(err(&mut s, "bind_slot", bind("weak")).contains("stop"));

        let g = graph(&mut s);
        let id = SlotBinding::generate_id(A, "slot:box.rt");
        assert_eq!(g["bindings"].as_array().unwrap().len(), 1);
        assert_eq!(g["bindings"][0]["id"], json!(id));
        assert_eq!(g["bindings"][0]["provider_id"], "provider:box.rt:p2");

        ok(&mut s, "unbind_slot", json!({"binding_id": id}));
        assert_eq!(graph(&mut s)["bindings"], json!([]));
    }

    #[test]
    fn edits_reach_the_disk_only_when_saved() {
        let (dir, mut s) = stored();
        ok(&mut s, "create_group", json!({"name": "kept"}));
        ok(&mut s, "save_graph", json!({}));
        ok(&mut s, "create_group", json!({"name": "dropped"}));
        let on_disk = EcosystemGraph::load(dir.path()).unwrap();
        assert_eq!(on_disk.groups().len(), 1);

        ok(&mut s, "reload_graph", json!({}));
        let g = graph(&mut s);
        assert_eq!(g["groups"].as_array().unwrap().len(), 1);
        assert_eq!(g["groups"][0]["name"], "kept");
    }

    #[test]
    fn a_reload_that_fails_keeps_the_open_graph() {
        let (dir, mut s) = stored();
        ok(&mut s, "create_group", json!({"name": "unsaved"}));
        std::fs::write(dir.path().join("graph.json"), "{broken").unwrap();
        assert!(err(&mut s, "reload_graph", json!({})).contains("Failed to load"));
        assert_eq!(graph(&mut s)["groups"][0]["name"], "unsaved");
    }
}

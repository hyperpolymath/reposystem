// SPDX-License-Identifier: MPL-2.0
// SPDX-FileCopyrightText: 2025 Jonathan D.A. Jewell
//
//! Reposystem CLI - Railway yard for your repository ecosystem

use anyhow::Result;
use clap::{CommandFactory, Parser, Subcommand};

// Use the library modules
use reposystem::{commands, config};

#[derive(Parser)]
#[command(name = "reposystem")]
#[command(author, version, about, long_about = None)]
#[command(propagate_version = true)]
struct Cli {
    /// Increase verbosity (-v, -vv, -vvv)
    #[arg(short, long, action = clap::ArgAction::Count)]
    verbose: u8,

    /// Quiet mode (suppress non-error output)
    #[arg(short, long)]
    quiet: bool,

    /// Configuration file path
    #[arg(short, long, env = "REPOSYSTEM_CONFIG")]
    config: Option<std::path::PathBuf>,

    /// Data directory override
    #[arg(long, env = "REPOSYSTEM_DATA_DIR")]
    data_dir: Option<std::path::PathBuf>,

    /// Disable colored output
    #[arg(long, env = "NO_COLOR")]
    no_color: bool,

    /// Output in JSON format
    #[arg(long)]
    json: bool,

    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Scan repositories and build dependency graph
    Scan {
        /// Path to scan
        #[arg(default_value = ".")]
        path: std::path::PathBuf,

        /// Deep scan with full metadata
        #[arg(long)]
        deep: bool,

        /// Shallow scan (fast)
        #[arg(long)]
        shallow: bool,

        /// Extract metadata
        #[arg(long)]
        metadata: bool,

        /// Detect workspaces (Cargo, npm, etc.)
        #[arg(long)]
        detect_workspaces: bool,
    },

    /// Import the estate from a manifest (repos.toml) into the graph
    Import {
        /// Import source (currently: manifest)
        #[arg(default_value = "manifest")]
        source: String,

        /// Path to the manifest (defaults to repos.toml)
        #[arg(long)]
        manifest: Option<std::path::PathBuf>,

        /// Path to the groups file (defaults to repos.groups.toml)
        #[arg(long)]
        groups: Option<std::path::PathBuf>,

        /// Estate id to stamp on imported nodes
        #[arg(long, default_value = "estate:hyperpolymath")]
        estate: String,

        /// Estate display name
        #[arg(long)]
        estate_name: Option<String>,
    },

    /// Launch interactive TUI
    View {
        /// Show only what is annotated with this aspect
        #[arg(long)]
        aspect: Option<String>,
    },

    /// Export graph to various formats
    Export {
        /// Output format (dot, json, estate-json, yaml, toml)
        #[arg(short, long, default_value = "dot")]
        format: String,

        /// Output file (stdout if not specified)
        #[arg(short, long)]
        output: Option<std::path::PathBuf>,

        /// Filter by aspect
        #[arg(long)]
        aspect: Option<String>,

        /// Export the graph as it would be under this scenario
        #[arg(long)]
        scenario: Option<String>,
    },

    /// Manage edges (relationships) between repositories
    Edge {
        /// Action: add, remove, list
        action: String,

        /// Source repository (name or ID)
        #[arg(long)]
        from: Option<String>,

        /// Target repository (name or ID)
        #[arg(long)]
        to: Option<String>,

        /// Relationship type: uses, provides, extends, mirrors, replaces
        #[arg(long, default_value = "uses")]
        rel: Option<String>,

        /// Channel type: api, artifact, config, runtime, human, unknown
        #[arg(long)]
        channel: Option<String>,

        /// Human-readable label
        #[arg(long)]
        label: Option<String>,

        /// Evidence reference (file path, URL, etc.)
        #[arg(long)]
        evidence: Option<String>,
    },

    /// Manage repository groups
    Group {
        /// Action: create, add, remove, delete, list, show
        action: String,

        /// Group name
        name: Option<String>,

        /// Repositories to add/remove
        repos: Vec<String>,
    },

    /// Manage aspect annotations
    Aspect {
        /// Action: tag, remove, list, show, filter
        action: String,

        /// Target repository or edge (name or ID)
        #[arg(long)]
        target: Option<String>,

        /// Aspect name (security, reliability, etc.)
        #[arg(long)]
        aspect: Option<String>,

        /// Weight (0-3)
        #[arg(long)]
        weight: Option<u8>,

        /// Polarity: risk, strength, neutral
        #[arg(long)]
        polarity: Option<String>,

        /// Reason for annotation
        #[arg(long)]
        reason: Option<String>,

        /// Evidence reference
        #[arg(long)]
        evidence: Option<String>,
    },

    /// Manage scenarios
    Scenario(Box<ScenarioArgs>),

    /// Manage slots (swappable capabilities)
    Slot {
        /// Action: create, delete, list, show
        action: String,

        /// Slot name
        name: Option<String>,

        /// Slot category (e.g., container, router, auth)
        #[arg(long)]
        category: Option<String>,

        /// Interface version
        #[arg(long = "iface-version")]
        iface_version: Option<String>,

        /// Description
        #[arg(long)]
        description: Option<String>,

        /// Required capabilities (comma-separated)
        #[arg(long)]
        capabilities: Option<String>,
    },

    /// Manage providers (slot implementations)
    Provider {
        /// Action: create, delete, list, show
        action: String,

        /// Provider name
        name: Option<String>,

        /// Slot ID this provider satisfies
        #[arg(long)]
        slot: Option<String>,

        /// Provider type: local, ecosystem, external, stub
        #[arg(long, rename_all = "lowercase")]
        provider_type: Option<String>,

        /// Repository that implements this provider
        #[arg(long)]
        repo: Option<String>,

        /// External URI (for ecosystem/external providers)
        #[arg(long)]
        uri: Option<String>,

        /// Interface version
        #[arg(long = "iface-version")]
        iface_version: Option<String>,

        /// Capabilities (comma-separated)
        #[arg(long)]
        capabilities: Option<String>,

        /// Priority for auto-selection (higher = preferred)
        #[arg(long)]
        priority: Option<i32>,

        /// Mark as fallback provider
        #[arg(long)]
        fallback: bool,
    },

    /// Manage slot bindings (consumer -> provider)
    Binding {
        /// Action: bind, unbind, list, show
        action: String,

        /// Consumer repository
        #[arg(long)]
        consumer: Option<String>,

        /// Slot ID
        #[arg(long)]
        slot: Option<String>,

        /// Provider ID or name
        #[arg(long)]
        provider: Option<String>,
    },

    /// Generate and manage plans
    Plan {
        /// Action: create, list, show, diff, rollback, delete
        action: String,

        /// Plan name or ID
        name: Option<String>,

        /// Scenario to create plan from
        #[arg(long)]
        scenario: Option<String>,

        /// Plan description
        #[arg(long)]
        description: Option<String>,
    },

    /// Apply plans and manage execution
    Apply {
        /// Action: apply, undo, status
        action: String,

        /// Plan name or ID
        name: Option<String>,

        /// Dry-run mode (show what would happen)
        #[arg(long)]
        dry_run: bool,

        /// Auto-rollback on failure
        #[arg(long)]
        auto_rollback: bool,

        /// Skip health check after apply
        #[arg(long)]
        skip_health_check: bool,
    },

    /// Identify weak links in ecosystem
    WeakLinks {
        /// Aspect to analyze
        #[arg(long)]
        aspect: Option<String>,

        /// Minimum severity
        #[arg(long)]
        severity: Option<String>,
    },

    /// Get or set configuration
    Config {
        /// Configuration key: data_dir, log_level (or `list` to show all)
        key: String,

        /// Value to set (omit to get)
        value: Option<String>,
    },

    /// Generate shell completions
    Completions {
        /// Shell type (bash, zsh, fish, powershell)
        shell: clap_complete::Shell,
    },
}

// Boxed in `Commands`, because it is much larger than the other variants.
#[derive(clap::Args)]
struct ScenarioArgs {
    /// Action: create, delete, list, show, compare, add-op, remove-op
    action: String,

    /// Scenario name (required for all but list)
    name: Option<String>,

    /// Base scenario for comparison
    #[arg(long)]
    base: Option<String>,

    /// Operation to add: add-edge, remove-edge, set-group, add-annotation,
    /// remove-annotation
    #[arg(long)]
    op: Option<String>,

    /// Edge source repository (add-edge, remove-edge)
    #[arg(long)]
    from: Option<String>,

    /// Edge target repository (add-edge, remove-edge)
    #[arg(long)]
    to: Option<String>,

    /// Relation type of the new edge [default: uses]
    #[arg(long)]
    rel: Option<String>,

    /// Channel of the new edge [default: unknown]
    #[arg(long)]
    channel: Option<String>,

    /// Label of the new edge
    #[arg(long)]
    label: Option<String>,

    /// Edge ID to remove, instead of --from and --to
    #[arg(long)]
    edge: Option<String>,

    /// Group whose members to set (set-group)
    #[arg(long)]
    group: Option<String>,

    /// New group members (set-group), comma-separated
    #[arg(long, value_delimiter = ',')]
    repos: Vec<String>,

    /// Repository or edge an annotation is on
    #[arg(long)]
    target: Option<String>,

    /// Aspect of an annotation
    #[arg(long)]
    aspect: Option<String>,

    /// Weight of the new annotation (0-3)
    #[arg(long)]
    weight: Option<u8>,

    /// Polarity of the new annotation: risk, strength, neutral
    #[arg(long)]
    polarity: Option<String>,

    /// Reason for the new annotation
    #[arg(long)]
    reason: Option<String>,

    /// Number of the operation to remove, as shown by `show`
    #[arg(long)]
    index: Option<usize>,
}

fn main() -> Result<()> {
    let cli = Cli::parse();

    // `config` may create the file named by --config; everything else needs it.
    if let Some(path) = &cli.config {
        if !path.exists() && !matches!(cli.command, Commands::Config { .. }) {
            anyhow::bail!("Config file not found: {}", path.display());
        }
    }
    let settings = config::load(&config::path(cli.config.as_deref()))?;

    // Commands read the data directory from the environment. Resolve flag, then
    // environment (both via clap), then config file into it, before any thread
    // starts.
    if let Some(dir) = cli.data_dir.as_ref().or(settings.data_dir.as_ref()) {
        std::env::set_var("REPOSYSTEM_DATA_DIR", dir);
    }

    // Initialize logging
    let log_level = match cli.verbose {
        0 if cli.quiet => tracing::Level::ERROR,
        0 => settings
            .log_level
            .as_deref()
            .and_then(|level| level.parse().ok())
            .unwrap_or(tracing::Level::INFO),
        1 => tracing::Level::DEBUG,
        _ => tracing::Level::TRACE,
    };

    // Logs go to stderr so that command output piped from stdout (e.g.
    // `export --format estate-json`) is never contaminated by log lines.
    tracing_subscriber::fmt()
        .with_max_level(log_level)
        .with_target(false)
        .with_writer(std::io::stderr)
        .init();

    // Execute command
    match cli.command {
        Commands::Scan {
            path,
            deep,
            shallow,
            metadata,
            detect_workspaces,
        } => {
            let args = commands::scan::ScanArgs {
                shallow,
                deep: deep || metadata,
                detect_workspaces,
            };
            commands::scan::run(&path, args, cli.json)
        }
        Commands::Import {
            source,
            manifest,
            groups,
            estate,
            estate_name,
        } => {
            let args = commands::import::ImportArgs {
                manifest,
                groups,
                estate,
                estate_name,
            };
            commands::import::run(&source, args)
        }
        Commands::View { aspect } => commands::view::run(aspect.as_deref()),
        Commands::Export {
            format,
            output,
            aspect,
            scenario,
        } => commands::export::run(&format, output, aspect.as_deref(), scenario.as_deref()),
        Commands::Edge {
            action,
            from,
            to,
            rel,
            channel,
            label,
            evidence,
        } => commands::edge::run(
            &action,
            from.as_deref(),
            to.as_deref(),
            rel.as_deref(),
            channel.as_deref(),
            label.as_deref(),
            evidence.as_deref(),
        ),
        Commands::Group {
            action,
            name,
            repos,
        } => commands::group::run(&action, name.as_deref(), &repos),
        Commands::Aspect {
            action,
            target,
            aspect,
            weight,
            polarity,
            reason,
            evidence,
        } => {
            let args = commands::aspect::AspectArgs {
                weight,
                polarity,
                reason,
                evidence,
            };
            commands::aspect::run(&action, target.as_deref(), aspect.as_deref(), args)
        }
        Commands::Scenario(cmd) => {
            let args = commands::scenario::OpArgs {
                op: cmd.op,
                from: cmd.from,
                to: cmd.to,
                rel: cmd.rel,
                channel: cmd.channel,
                label: cmd.label,
                edge: cmd.edge,
                group: cmd.group,
                repos: cmd.repos,
                target: cmd.target,
                aspect: cmd.aspect,
                weight: cmd.weight,
                polarity: cmd.polarity,
                reason: cmd.reason,
                index: cmd.index,
            };
            let (name, base) = (cmd.name.as_deref(), cmd.base.as_deref());
            commands::scenario::run(&cmd.action, name, base, &args)
        }
        Commands::Slot {
            action,
            name,
            category,
            iface_version,
            description,
            capabilities,
        } => {
            let args = commands::slot::SlotArgs {
                category,
                version: iface_version,
                description,
                capabilities,
            };
            commands::slot::run_slot(&action, name.as_deref(), args)
        }
        Commands::Provider {
            action,
            name,
            slot,
            provider_type,
            repo,
            uri,
            iface_version,
            capabilities,
            priority,
            fallback,
        } => {
            let args = commands::slot::ProviderArgs {
                slot,
                provider_type,
                repo,
                uri,
                version: iface_version,
                capabilities,
                priority,
                fallback,
            };
            commands::slot::run_provider(&action, name.as_deref(), args)
        }
        Commands::Binding {
            action,
            consumer,
            slot,
            provider,
        } => {
            let args = commands::slot::BindingArgs {
                consumer,
                slot,
                provider,
            };
            commands::slot::run_binding(&action, &args)
        }
        Commands::Plan {
            action,
            name,
            scenario,
            description,
        } => {
            let args = commands::plan::PlanArgs {
                scenario,
                name: name.clone(),
                description,
            };
            commands::plan::run(&action, name, args)
        }
        Commands::Apply {
            action,
            name,
            dry_run,
            auto_rollback,
            skip_health_check,
        } => {
            let args = commands::apply::ApplyArgs {
                dry_run,
                auto_rollback,
                skip_health_check,
            };
            commands::apply::run(&action, name.as_deref(), &args)
        }
        Commands::WeakLinks { aspect, severity } => {
            commands::weak_links::run(aspect.as_deref(), severity.as_deref())
        }
        Commands::Config { key, value } => {
            commands::config::run(cli.config.as_deref(), &key, value)
        }
        Commands::Completions { shell } => commands::completions::run(shell, Cli::command()),
    }
}

// SPDX-License-Identifier: MPL-2.0
// SPDX-FileCopyrightText: 2025 Jonathan D.A. Jewell
//! Configuration management
//!
//! Settings live in a TOML file. Precedence for each setting is:
//! command-line flag, environment variable, config file, built-in default.

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

/// Keys accepted by `reposystem config`.
pub const KEYS: [&str; 2] = ["data_dir", "log_level"];

const LOG_LEVELS: [&str; 5] = ["trace", "debug", "info", "warn", "error"];

/// Settings read from the config file; `None` means "not set there".
///
/// Unknown tables and keys are ignored, so one file can be shared with other
/// tools.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Config {
    /// Directory for persistent data (graph, aspects)
    pub data_dir: Option<PathBuf>,
    /// Log level (trace, debug, info, warn, error)
    pub log_level: Option<String>,
}

/// Resolve the config file path: the explicit one, else the per-user default.
#[must_use]
pub fn path(explicit: Option<&Path>) -> PathBuf {
    explicit.map_or_else(
        || {
            directories::ProjectDirs::from("org", "hyperpolymath", "reposystem").map_or_else(
                || PathBuf::from(".reposystem/config.toml"),
                |d| d.config_dir().join("config.toml"),
            )
        },
        Path::to_path_buf,
    )
}

fn read_table(path: &Path) -> Result<toml::Table> {
    if !path.exists() {
        return Ok(toml::Table::new());
    }
    fs::read_to_string(path)
        .with_context(|| format!("Failed to read config {}", path.display()))?
        .parse()
        .with_context(|| format!("Failed to parse config {}", path.display()))
}

fn parse(table: toml::Table, path: &Path) -> Result<Config> {
    let config: Config = table
        .try_into()
        .with_context(|| format!("Invalid setting in config {}", path.display()))?;
    if let Some(level) = &config.log_level {
        check_log_level(level)
            .with_context(|| format!("Invalid setting in config {}", path.display()))?;
    }
    Ok(config)
}

fn check_log_level(level: &str) -> Result<()> {
    if !LOG_LEVELS.contains(&level) {
        anyhow::bail!(
            "Invalid log_level: {level}. Valid: {}",
            LOG_LEVELS.join(", ")
        );
    }
    Ok(())
}

fn check_key(key: &str) -> Result<()> {
    if !KEYS.contains(&key) {
        anyhow::bail!("Unknown config key: {key}. Valid: {}", KEYS.join(", "));
    }
    Ok(())
}

/// Load the config file. A missing file yields an empty config.
///
/// # Errors
/// Returns an error if the file is unreadable, malformed or holds an invalid
/// value.
pub fn load(path: &Path) -> Result<Config> {
    parse(read_table(path)?, path)
}

/// Get the effective value of `key`.
///
/// # Errors
/// Returns an error for an unknown key or an invalid config file.
pub fn get(path: &Path, key: &str) -> Result<String> {
    check_key(key)?;
    let config = load(path)?;
    Ok(match key {
        // `data_dir()` sees the flag, environment and config file, because
        // `main` resolves them into REPOSYSTEM_DATA_DIR.
        "data_dir" => match std::env::var_os("REPOSYSTEM_DATA_DIR") {
            Some(dir) => PathBuf::from(dir).display().to_string(),
            None => match config.data_dir {
                Some(dir) => dir.display().to_string(),
                None => crate::commands::data_dir()?.display().to_string(),
            },
        },
        _ => config.log_level.unwrap_or_else(|| "info".into()),
    })
}

/// Set `key` in the config file, keeping every other entry's value.
///
/// The file is rewritten from its parsed form, so comments in it are lost.
///
/// # Errors
/// Returns an error for an unknown key, an invalid value, a malformed existing
/// file (which is left untouched) or a write failure.
pub fn set(path: &Path, key: &str, value: &str) -> Result<()> {
    check_key(key)?;
    let mut table = read_table(path)?;
    table.insert(key.into(), toml::Value::String(value.into()));
    parse(table.clone(), path)?;

    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)
            .with_context(|| format!("Failed to create directory {}", dir.display()))?;
    }
    fs::write(path, toml::to_string_pretty(&table)?)
        .with_context(|| format!("Failed to write config {}", path.display()))
}

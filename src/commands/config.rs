// SPDX-License-Identifier: MPL-2.0
// SPDX-FileCopyrightText: 2025 Jonathan D.A. Jewell
//! Configuration management commands

use crate::config;
use anyhow::Result;
use std::path::Path;

/// Get or set a configuration value.
///
/// `file` is the explicit `--config` path; without it the per-user config file
/// is used. `list` prints every key with its effective value.
///
/// # Errors
/// Returns an error if the key is unknown, the value is not valid, or the config
/// file cannot be read or written.
pub fn run(file: Option<&Path>, key: &str, value: Option<String>) -> Result<()> {
    let path = config::path(file);
    match value {
        Some(v) => {
            config::set(&path, key, &v)?;
            println!("{key} = {v} ({})", path.display());
        }
        None if key == "list" => {
            for k in config::KEYS {
                println!("{k} = {}", config::get(&path, k)?);
            }
        }
        None => println!("{}", config::get(&path, key)?),
    }
    Ok(())
}

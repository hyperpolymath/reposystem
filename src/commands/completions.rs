// SPDX-License-Identifier: MPL-2.0
// SPDX-FileCopyrightText: 2025 Jonathan D.A. Jewell
//! Shell completion generation

use anyhow::Result;
use clap::Command;
use clap_complete::Shell;
use std::io::Write;

/// Write shell completions for `cmd` to stdout.
///
/// The script is rendered into memory first so that a write failure is
/// reported as an error instead of a panic inside `clap_complete`.
///
/// # Errors
/// Returns an error if the script cannot be written to stdout.
pub fn run(shell: Shell, mut cmd: Command) -> Result<()> {
    let name = cmd.get_name().to_string();
    let mut script = Vec::new();
    clap_complete::generate(shell, &mut cmd, name, &mut script);
    std::io::stdout().lock().write_all(&script)?;
    Ok(())
}

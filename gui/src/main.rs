// SPDX-License-Identifier: MPL-2.0
// SPDX-FileCopyrightText: 2025 Jonathan D.A. Jewell
//
//! Reposystem GUI — Railway yard visualization for repository ecosystem.
//!
//! A Gossamer window. The page is the AffineScript frontend in `frontend/`,
//! built into one HTML file that is compiled into this program; it calls the
//! functions in [`commands`] over Gossamer's IPC.

#![forbid(unsafe_code)]

mod commands;

use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};

use gossamer_rs::App;

use commands::{State, COMMANDS};

/// The frontend, built by `frontend/build.sh`.
const PAGE: &str = include_str!("../dist/index.html");

/// Resolve the data directory the way the CLI does, so both see one graph:
/// `REPOSYSTEM_DATA_DIR`, then `data_dir` in the config file, then the platform
/// default.
fn data_dir() -> anyhow::Result<PathBuf> {
    let settings = reposystem::config::load(&reposystem::config::path(None))?;
    match settings.data_dir {
        Some(dir) if std::env::var_os("REPOSYSTEM_DATA_DIR").is_none() => Ok(dir),
        _ => reposystem::commands::data_dir(),
    }
}

fn main() -> anyhow::Result<()> {
    // A graph that exists but cannot be read is fatal: starting empty would let
    // `save_graph` overwrite it.
    let state = State::open(data_dir()?)?;

    // Leaked so that every command can hold it; it lives as long as the process.
    let state: &'static Mutex<State> = Box::leak(Box::new(Mutex::new(state)));

    let mut app = App::new("Reposystem - Railway Yard", 1200, 800)?;
    for (name, command) in COMMANDS {
        app.command(name, move |args| {
            let mut state = state.lock().unwrap_or_else(PoisonError::into_inner);
            command(&mut state, &args)
        });
    }

    app.load_html(PAGE)?;
    app.run();
    Ok(())
}

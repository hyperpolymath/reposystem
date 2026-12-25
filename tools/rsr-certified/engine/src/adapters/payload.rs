// SPDX-License-Identifier: MPL-2.0
// Copyright (c) Jonathan D.A. Jewell <j.d.a.jewell@open.ac.uk>
//! Helpers for reading webhook payloads

use crate::{Result, RsrError};
use serde_json::Value;

/// A string, or empty if absent.
pub(super) fn text(value: &Value) -> String {
    value.as_str().unwrap_or_default().to_string()
}

/// The strings of an array, or none if absent.
pub(super) fn texts(value: &Value) -> Vec<String> {
    let items = value.as_array().into_iter().flatten();
    items.filter_map(|v| v.as_str().map(String::from)).collect()
}

/// Split `owner/repo`; the owner keeps any subgroups (`group/sub/repo`).
pub(super) fn split_path(value: &Value) -> Result<(String, String)> {
    value
        .as_str()
        .and_then(|path| path.rsplit_once('/'))
        .map(|(owner, repo)| (owner.to_string(), repo.to_string()))
        .ok_or_else(|| RsrError::Platform("Payload does not name a repository".to_string()))
}

/// The error for an event this server does not handle.
pub(super) fn unsupported<T>(event: &str) -> Result<T> {
    Err(RsrError::Platform(format!(
        "Unsupported event type: {event}"
    )))
}

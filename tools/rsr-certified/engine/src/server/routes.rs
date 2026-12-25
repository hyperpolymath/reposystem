// SPDX-License-Identifier: MPL-2.0
// Copyright (c) Jonathan D.A. Jewell <j.d.a.jewell@open.ac.uk>
//! HTTP route handlers

use super::webhook::WebhookState;
use axum::{
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use serde::Deserialize;
use std::sync::Arc;

/// Health check endpoint
pub async fn health() -> impl IntoResponse {
    Json(serde_json::json!({
        "status": "healthy",
        "version": env!("CARGO_PKG_VERSION"),
    }))
}

/// Prometheus metrics endpoint
pub async fn metrics() -> impl IntoResponse {
    // TODO: Implement actual metrics collection
    let metrics = r#"
# HELP rsr_checks_total Total number of compliance checks performed
# TYPE rsr_checks_total counter
rsr_checks_total 0

# HELP rsr_webhooks_received_total Total webhooks received by platform
# TYPE rsr_webhooks_received_total counter
rsr_webhooks_received_total{platform="github"} 0
rsr_webhooks_received_total{platform="gitlab"} 0
rsr_webhooks_received_total{platform="bitbucket"} 0

# HELP rsr_certification_tier Current certification tier distribution
# TYPE rsr_certification_tier gauge
rsr_certification_tier{tier="rhodium"} 0
rsr_certification_tier{tier="gold"} 0
rsr_certification_tier{tier="silver"} 0
rsr_certification_tier{tier="bronze"} 0
"#;

    (
        StatusCode::OK,
        [("content-type", "text/plain; version=0.0.4")],
        metrics,
    )
}

#[derive(Deserialize)]
pub struct RepoPath {
    owner: String,
    repo: String,
}

#[derive(Deserialize)]
pub struct StatusQuery {
    platform: Option<String>,
    branch: Option<String>,
}

/// Get compliance status for a repository
pub async fn get_repo_status(
    Path(RepoPath { owner, repo }): Path<RepoPath>,
    Query(query): Query<StatusQuery>,
) -> impl IntoResponse {
    let _ = query.branch;
    not_checked(query.platform.as_deref(), &owner, &repo)
}

/// The answer for a repository without a stored result.
///
/// TODO: look results up once webhook events are processed and stored. Until
/// then no repository has one, and none may be shown as certified.
fn not_checked(platform: Option<&str>, owner: &str, repo: &str) -> impl IntoResponse {
    (
        StatusCode::NOT_FOUND,
        Json(serde_json::json!({
            "platform": platform.unwrap_or("github"),
            "owner": owner,
            "repo": repo,
            "error": "No compliance result for this repository"
        })),
    )
}

#[derive(Deserialize)]
pub struct BadgeQuery {
    style: Option<String>,
}

/// Generate compliance badge SVG
pub async fn get_badge(
    Path(RepoPath { owner: _, repo: _ }): Path<RepoPath>,
    Query(query): Query<BadgeQuery>,
) -> Response {
    let _style = query.style.unwrap_or_else(|| "flat".to_string());

    // No results are stored yet; see `not_checked`.
    let svg = generate_badge_svg("#9f9f9f", "unknown");

    (
        StatusCode::OK,
        [
            ("content-type", "image/svg+xml"),
            ("cache-control", "max-age=300"),
        ],
        svg,
    )
        .into_response()
}

fn generate_badge_svg(color: &str, label: &str) -> String {
    // The namespace is an identifier, not a link: it must be exactly this URI,
    // or browsers do not draw the image.
    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="20">
<linearGradient id="b" x2="0" y2="100%">
<stop offset="0" stop-color="#bbb" stop-opacity=".1"/>
<stop offset="1" stop-opacity=".1"/>
</linearGradient>
<clipPath id="a">
<rect width="120" height="20" rx="3" fill="#fff"/>
</clipPath>
<g clip-path="url(#a)">
<path fill="#555" d="M0 0h45v20H0z"/>
<path fill="{}" d="M45 0h75v20H45z"/>
<path fill="url(#b)" d="M0 0h120v20H0z"/>
</g>
<g fill="#fff" text-anchor="middle" font-family="Verdana,sans-serif" font-size="11">
<text x="22.5" y="15" fill="#010101" fill-opacity=".3">RSR</text>
<text x="22.5" y="14">RSR</text>
<text x="82.5" y="15" fill="#010101" fill-opacity=".3">{}</text>
<text x="82.5" y="14">{}</text>
</g>
</svg>"##,
        color, label, label
    )
}

/// Get detailed compliance report
pub async fn get_report(
    Path(RepoPath { owner, repo }): Path<RepoPath>,
) -> impl IntoResponse {
    not_checked(None, &owner, &repo)
}

/// Handle incoming webhooks from git platforms
pub async fn handle_webhook(
    State(state): State<Arc<WebhookState>>,
    Path(platform): Path<String>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> impl IntoResponse {
    tracing::info!("Received webhook from platform: {}", platform);

    // Convert headers to our format
    let headers_map: std::collections::HashMap<String, String> = headers
        .iter()
        .filter_map(|(k, v)| {
            v.to_str()
                .ok()
                .map(|v| (k.as_str().to_lowercase(), v.to_string()))
        })
        .collect();

    // Get the appropriate adapter
    let platform = platform.to_lowercase();
    let Some(config) = state.config(&platform) else {
        return (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({ "error": "Platform not enabled" })),
        );
    };
    let adapter = match crate::adapters::AdapterFactory::create(&platform, config.clone()) {
        Ok(a) => a,
        Err(e) => {
            tracing::error!("Failed to create adapter: {}", e);
            return (
                StatusCode::BAD_REQUEST,
                Json(serde_json::json!({ "error": format!("Unknown platform: {}", platform) })),
            );
        }
    };

    // Verify webhook signature
    match adapter.verify_webhook(&body, &headers_map) {
        Ok(true) => {}
        Ok(false) | Err(_) => {
            tracing::warn!("Webhook signature verification failed for {}", platform);
            return (
                StatusCode::UNAUTHORIZED,
                Json(serde_json::json!({ "error": "Invalid signature" })),
            );
        }
    }

    // Parse the webhook
    match adapter.parse_webhook(&body, &headers_map) {
        Ok(event) => {
            // Acknowledge a repeat, so the sender stops retrying, but do not
            // process it again.
            if !state.first_time(&platform, &body) {
                tracing::warn!("Ignoring repeated {} webhook", platform);
                return (
                    StatusCode::OK,
                    Json(serde_json::json!({ "status": "duplicate" })),
                );
            }

            tracing::info!(
                "Parsed {} event for {}/{}",
                platform,
                event.repo_owner(),
                event.repo_name()
            );

            // TODO: Queue the event for async processing
            // For now, just acknowledge receipt

            (
                StatusCode::OK,
                Json(serde_json::json!({
                    "status": "received",
                    "repo": format!("{}/{}", event.repo_owner(), event.repo_name())
                })),
            )
        }
        Err(e) => {
            tracing::error!("Failed to parse webhook: {}", e);
            (
                StatusCode::BAD_REQUEST,
                Json(serde_json::json!({ "error": format!("Failed to parse: {}", e) })),
            )
        }
    }
}

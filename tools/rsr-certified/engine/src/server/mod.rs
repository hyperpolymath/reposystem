// SPDX-License-Identifier: MPL-2.0
// Copyright (c) Jonathan D.A. Jewell <j.d.a.jewell@open.ac.uk>
//! HTTP server for receiving webhooks and serving the API

pub mod routes;
pub mod webhook;

use crate::adapters::AdapterConfig;
use crate::Result;
use axum::{
    routing::{get, post},
    Router,
};
use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::Arc;
use tower_http::trace::TraceLayer;
use webhook::WebhookState;

/// Run the RSR webhook server
///
/// Webhook secrets come from the environment (`GITHUB_WEBHOOK_SECRET`, …). A
/// platform without one is served, but all its webhooks are refused.
pub async fn run(host: &str, port: u16, platforms: &[&str]) -> Result<()> {
    let configs: HashMap<String, AdapterConfig> = platforms
        .iter()
        .map(|platform| {
            let platform = platform.to_lowercase();
            let config = AdapterConfig::from_env(&platform);
            (platform, config)
        })
        .collect();
    for (platform, config) in &configs {
        if config.webhook_secret.is_none() {
            tracing::warn!(
                "{}_WEBHOOK_SECRET is not set: all {} webhooks will be refused",
                platform.to_uppercase(),
                platform
            );
        }
    }
    let app = create_router(WebhookState::new(configs));

    let addr: SocketAddr = format!("{}:{}", host, port).parse().map_err(|e| {
        crate::RsrError::Config(format!("Invalid address: {}", e))
    })?;

    tracing::info!("Starting RSR server on {}", addr);

    let listener = tokio::net::TcpListener::bind(addr).await?;
    axum::serve(listener, app).await.map_err(|e| {
        crate::RsrError::Platform(format!("Server error: {}", e))
    })?;

    Ok(())
}

fn create_router(webhooks: WebhookState) -> Router {
    Router::new()
        .route("/health", get(routes::health))
        .route("/metrics", get(routes::metrics))
        .route("/api/v1/repo/{owner}/{repo}/status", get(routes::get_repo_status))
        .route("/api/v1/repo/{owner}/{repo}/badge", get(routes::get_badge))
        .route("/api/v1/repo/{owner}/{repo}/report", get(routes::get_report))
        .route("/webhook/{platform}", post(routes::handle_webhook))
        .with_state(Arc::new(webhooks))
        .layer(TraceLayer::new_for_http())
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::{to_bytes, Body};
    use axum::http::{Request, StatusCode};
    use hmac::{Hmac, KeyInit, Mac};
    use tower::ServiceExt;

    const SECRET: &str = "s3cret";

    fn router(secret: Option<&str>) -> Router {
        let mut config = AdapterConfig::new();
        config.webhook_secret = secret.map(String::from);
        create_router(WebhookState::new(HashMap::from([(
            "github".to_string(),
            config,
        )])))
    }

    fn push(message: &str) -> String {
        serde_json::json!({
            "ref": "refs/heads/main",
            "after": "abc",
            "repository": { "name": "r", "owner": { "login": "o" } },
            "pusher": { "name": "p" },
            "commits": [{ "id": "abc", "message": message }]
        })
        .to_string()
    }

    fn sign(body: &str) -> String {
        let mut mac = Hmac::<sha2::Sha256>::new_from_slice(SECRET.as_bytes()).unwrap();
        mac.update(body.as_bytes());
        format!("sha256={}", hex::encode(mac.finalize().into_bytes()))
    }

    async fn post_to(
        app: &Router,
        path: &str,
        body: &str,
        signature: Option<&str>,
        delivery: &str,
    ) -> (StatusCode, String) {
        let mut request = Request::post(path)
            .header("X-GitHub-Event", "push")
            .header("X-GitHub-Delivery", delivery);
        if let Some(signature) = signature {
            request = request.header("X-Hub-Signature-256", signature);
        }
        let request = request.body(Body::from(body.to_string())).unwrap();
        let response = app.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let body = to_bytes(response.into_body(), 65_536).await.unwrap();
        (status, String::from_utf8(body.to_vec()).unwrap())
    }

    #[tokio::test]
    async fn signed_webhook_is_received() {
        let body = push("one");
        let app = router(Some(SECRET));
        let (status, reply) =
            post_to(&app, "/webhook/github", &body, Some(&sign(&body)), "1").await;
        assert_eq!(status, StatusCode::OK, "{reply}");
        assert!(reply.contains("received") && reply.contains("o/r"), "{reply}");
    }

    #[tokio::test]
    async fn unauthenticated_webhooks_are_refused() {
        let body = push("one");
        let good = sign(&body);
        let wrong = sign("something else");
        for (secret, signature) in [
            (Some(SECRET), None),
            (Some(SECRET), Some(wrong.as_str())),
            (Some(SECRET), Some("sha256=")),
            (Some(""), Some(good.as_str())),
            (None, Some(good.as_str())),
            (None, None),
        ] {
            let app = router(secret);
            let (status, _) = post_to(&app, "/webhook/github", &body, signature, "1").await;
            assert_eq!(status, StatusCode::UNAUTHORIZED, "{secret:?} {signature:?}");
        }
    }

    #[tokio::test]
    async fn replayed_webhook_is_not_processed_again() {
        let app = router(Some(SECRET));
        let (one, two) = (push("one"), push("two"));
        // A replay can change unsigned headers such as the delivery ID.
        for (body, delivery, expected) in [
            (&one, "1", "received"),
            (&one, "1", "duplicate"),
            (&one, "2", "duplicate"),
            (&two, "3", "received"),
        ] {
            let (status, reply) =
                post_to(&app, "/webhook/github", body, Some(&sign(body)), delivery).await;
            assert_eq!(status, StatusCode::OK);
            assert!(reply.contains(expected), "{delivery}: {reply}");
        }
    }

    #[tokio::test]
    async fn refused_webhook_does_not_block_the_real_one() {
        let app = router(Some(SECRET));
        let body = push("one");
        let (status, _) = post_to(&app, "/webhook/github", &body, None, "1").await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        let (_, reply) = post_to(&app, "/webhook/github", &body, Some(&sign(&body)), "1").await;
        assert!(reply.contains("received"), "{reply}");
    }

    #[tokio::test]
    async fn unchecked_repositories_are_not_shown_as_certified() {
        let app = router(Some(SECRET));
        for (path, expected) in [
            ("status", StatusCode::NOT_FOUND),
            ("report", StatusCode::NOT_FOUND),
            ("badge", StatusCode::OK),
        ] {
            let uri = format!("/api/v1/repo/o/r/{path}");
            let request = Request::get(uri).body(Body::empty()).unwrap();
            let response = app.clone().oneshot(request).await.unwrap();
            assert_eq!(response.status(), expected, "{path}");
            let body = to_bytes(response.into_body(), 65_536).await.unwrap();
            let body = String::from_utf8(body.to_vec()).unwrap();
            assert!(!body.contains("RSR-") && !body.contains("silver"), "{body}");
            if path == "badge" {
                assert!(body.contains("unknown"));
                assert!(body.contains(r#"xmlns="http://www.w3.org/2000/svg""#));
            }
        }
    }

    #[tokio::test]
    async fn only_enabled_platforms_are_served() {
        let app = router(Some(SECRET));
        for path in ["/webhook/gitlab", "/webhook/nonsense"] {
            let (status, _) = post_to(&app, path, "{}", None, "1").await;
            assert_eq!(status, StatusCode::NOT_FOUND, "{path}");
        }
    }
}

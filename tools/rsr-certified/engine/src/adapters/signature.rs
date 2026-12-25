// SPDX-License-Identifier: MPL-2.0
// Copyright (c) Jonathan D.A. Jewell <j.d.a.jewell@open.ac.uk>
//! Webhook authentication shared by the platform adapters
//!
//! Every check fails closed: an unset or empty secret, or a missing or
//! malformed credential, is an error. All comparisons are constant-time.

use super::{AdapterConfig, Headers};
use crate::{Result, RsrError};
use hmac::{Hmac, KeyInit, Mac};
use sha2::{Digest, Sha256};

/// Prefix of GitHub-style signature headers: `sha256=<hex>`.
const SHA256_PREFIX: &str = "sha256=";

/// The configured webhook secret; unset and empty are both errors.
pub(super) fn secret(config: &AdapterConfig) -> Result<&str> {
    match config.webhook_secret.as_deref() {
        Some(secret) if !secret.is_empty() => Ok(secret),
        _ => {
            tracing::error!("Webhook rejected: no webhook secret is configured");
            Err(RsrError::WebhookVerification)
        }
    }
}

/// Get a header that must be present.
pub(super) fn header<'a>(headers: &'a Headers, name: &str) -> Result<&'a str> {
    headers
        .get(name)
        .map(String::as_str)
        .ok_or(RsrError::WebhookVerification)
}

/// Check a hex HMAC-SHA256 of `payload`.
pub(super) fn verify_hex(secret: &str, payload: &[u8], signature: &str) -> Result<bool> {
    let signature = hex::decode(signature).map_err(|_| RsrError::WebhookVerification)?;
    let mut mac = Hmac::<Sha256>::new_from_slice(secret.as_bytes())
        .map_err(|_| RsrError::WebhookVerification)?;
    mac.update(payload);
    // `verify_slice` compares in constant time and rejects a wrong length.
    Ok(mac.verify_slice(&signature).is_ok())
}

/// Check a `sha256=<hex>` HMAC-SHA256 of `payload`.
pub(super) fn verify_prefixed(secret: &str, payload: &[u8], signature: &str) -> Result<bool> {
    let hex = signature
        .strip_prefix(SHA256_PREFIX)
        .ok_or(RsrError::WebhookVerification)?;
    verify_hex(secret, payload, hex)
}

/// Check a shared token sent as is (GitLab).
pub(super) fn verify_token(secret: &str, token: &str) -> bool {
    // Comparing digests hides the length of the secret as well as its content.
    constant_time_eq(&Sha256::digest(secret), &Sha256::digest(token))
}

/// Compare two byte strings, always reading all of both when lengths match.
fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let diff = a.iter().zip(b).fold(0, |acc, (x, y)| acc | (x ^ y));
    std::hint::black_box(diff) == 0
}

#[cfg(test)]
mod tests {
    use crate::adapters::{AdapterConfig, AdapterFactory, Headers, PlatformAdapter};
    use crate::RsrError;

    // Test vector from GitHub's "Validating webhook deliveries" documentation.
    const SECRET: &str = "It's a Secret to Everybody";
    const BODY: &[u8] = b"Hello, World!";
    const HEX: &str = "757107ea0eb2509fc211221cce984b8a37570b6d7586c22c46f4379c8b043e17";

    /// Platform, header, and value that authenticates `BODY` with `SECRET`.
    fn schemes() -> Vec<(&'static str, &'static str, String)> {
        vec![
            ("github", "x-hub-signature-256", format!("sha256={HEX}")),
            ("gitea", "x-gitea-signature", HEX.into()),
            ("gitea", "x-hub-signature-256", format!("sha256={HEX}")),
            ("forgejo", "x-gitea-signature", HEX.into()),
            ("bitbucket", "x-hub-signature", format!("sha256={HEX}")),
            ("gitlab", "x-gitlab-token", SECRET.into()),
        ]
    }

    fn adapter(platform: &str, secret: Option<&str>) -> Box<dyn PlatformAdapter> {
        let mut config = AdapterConfig::new();
        config.webhook_secret = secret.map(String::from);
        AdapterFactory::create(platform, config).unwrap()
    }

    fn check(
        adapter: &dyn PlatformAdapter,
        header: Option<(&str, &str)>,
        body: &[u8],
    ) -> crate::Result<bool> {
        let headers: Headers = header
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .into_iter()
            .collect();
        adapter.verify_webhook(body, &headers)
    }

    fn verify(
        platform: &str,
        secret: Option<&str>,
        header: Option<(&str, &str)>,
        body: &[u8],
    ) -> crate::Result<bool> {
        check(adapter(platform, secret).as_ref(), header, body)
    }

    #[test]
    fn accepts_the_right_credential() {
        for (platform, name, value) in schemes() {
            let got = verify(platform, Some(SECRET), Some((name, &value)), BODY);
            assert!(matches!(got, Ok(true)), "{platform} {name}: {got:?}");
        }
    }

    #[test]
    fn rejects_every_wrong_credential() {
        for (platform, name, value) in schemes() {
            let mut bad = vec![
                String::new(),
                "sha256=".into(),
                "garbage".into(),
                value[..value.len() - 2].to_string(),
                format!("{value}00"),
                format!("sha1={HEX}"),
            ];
            // Flip each character in turn, so no position goes unchecked.
            for i in 0..value.len() {
                let mut bytes = value.clone().into_bytes();
                bytes[i] = if bytes[i] == b'0' { b'1' } else { b'0' };
                bad.push(String::from_utf8(bytes).unwrap());
            }
            let adapter = adapter(platform, Some(SECRET));
            for credential in bad {
                let got = check(adapter.as_ref(), Some((name, &credential)), BODY);
                assert!(
                    !matches!(got, Ok(true)),
                    "{platform} accepted {credential:?}"
                );
            }
        }
    }

    #[test]
    fn rejects_a_missing_credential() {
        for (platform, ..) in schemes() {
            let got = verify(platform, Some(SECRET), None, BODY);
            assert!(
                matches!(got, Err(RsrError::WebhookVerification)),
                "{platform}: {got:?}"
            );
        }
    }

    #[test]
    fn rejects_a_changed_body_or_secret() {
        for (platform, name, value) in schemes() {
            let header = Some((name, value.as_str()));
            let other = verify(platform, Some("another secret"), header, BODY);
            assert!(!matches!(other, Ok(true)), "{platform} secret");
            // GitLab's token does not cover the body.
            if platform != "gitlab" {
                let changed = verify(platform, Some(SECRET), header, b"Hello, World?");
                assert!(!matches!(changed, Ok(true)), "{platform} body");
            }
        }
    }

    #[test]
    fn rejects_everything_without_a_secret() {
        for (platform, name, value) in schemes() {
            for secret in [None, Some("")] {
                let adapter = adapter(platform, secret);
                for header in [None, Some((name, value.as_str())), Some((name, ""))] {
                    let got = check(adapter.as_ref(), header, BODY);
                    assert!(got.is_err(), "{platform} {secret:?} {header:?}");
                }
            }
        }
    }

    #[test]
    fn constant_time_eq_agrees_with_equality() {
        for (a, b) in [("", ""), ("a", "a"), ("a", "b"), ("ab", "a"), ("ab", "bb")] {
            assert_eq!(super::constant_time_eq(a.as_bytes(), b.as_bytes()), a == b);
        }
    }
}

// SPDX-License-Identifier: MPL-2.0
// Copyright (c) Jonathan D.A. Jewell <j.d.a.jewell@open.ac.uk>
//! Bitbucket platform adapter
//!
//! Supports Bitbucket Cloud (bitbucket.org).

use super::payload::{split_path, text, unsupported};
use super::{signature, AdapterConfig, Headers, PlatformAdapter, RepoMetadata};
use crate::events::*;
use crate::{ComplianceStatus, RepoRef, Result, RsrError};
use async_trait::async_trait;
use serde_json::Value;

const DEFAULT_API_URL: &str = "https://api.bitbucket.org/2.0";

pub struct BitbucketAdapter {
    config: AdapterConfig,
    client: reqwest::Client,
    api_url: String,
}

impl BitbucketAdapter {
    pub fn new(config: AdapterConfig) -> Self {
        let api_url = config.api_url.clone().unwrap_or_else(|| DEFAULT_API_URL.to_string());

        Self {
            config,
            client: reqwest::Client::new(),
            api_url,
        }
    }
}

#[async_trait]
impl PlatformAdapter for BitbucketAdapter {
    fn platform_id(&self) -> &'static str {
        "bitbucket"
    }

    fn verify_webhook(&self, payload: &[u8], headers: &Headers) -> Result<bool> {
        let secret = signature::secret(&self.config)?;
        let value = signature::header(headers, "x-hub-signature")?;
        signature::verify_prefixed(secret, payload, value)
    }

    fn parse_webhook(&self, payload: &[u8], headers: &Headers) -> Result<RepoEvent> {
        let event_type = headers
            .get("x-event-key")
            .ok_or_else(|| RsrError::Platform("Missing X-Event-Key header".to_string()))?;

        let json: serde_json::Value = serde_json::from_slice(payload)?;

        match event_type.as_str() {
            "repo:push" => parse_push(&json),
            "pullrequest:created" => parse_pull_request(&json, PullRequestAction::Opened),
            "pullrequest:updated" => parse_pull_request(&json, PullRequestAction::Edited),
            "pullrequest:fulfilled" => parse_pull_request(&json, PullRequestAction::Merged),
            "pullrequest:rejected" => parse_pull_request(&json, PullRequestAction::Closed),
            other => unsupported(other),
        }
    }

    async fn post_status(&self, repo: &RepoRef, commit_sha: &str, status: &ComplianceStatus) -> Result<()> {
        let Some(ref token) = self.config.api_token else {
            return Err(RsrError::Config("API token required for posting status".to_string()));
        };

        let url = format!(
            "{}/repositories/{}/{}/commit/{}/statuses/build",
            self.api_url, repo.owner, repo.repo, commit_sha
        );

        let state = if status.tier >= crate::CertificationTier::Bronze {
            "SUCCESSFUL"
        } else {
            "FAILED"
        };

        let body = serde_json::json!({
            "state": state,
            "key": "RSR-COMPLIANCE",
            "url": format!("https://rsr-certified.dev/report/{}/{}", repo.owner, repo.repo),
            "description": format!("RSR Compliance: {} ({:.0}%)", status.tier.code(), status.score * 100.0),
            "name": "RSR / Compliance Check"
        });

        let response = self.client
            .post(&url)
            .header("Authorization", format!("Bearer {}", token))
            .json(&body)
            .send()
            .await?;

        if !response.status().is_success() {
            let error_text = response.text().await.unwrap_or_default();
            return Err(RsrError::Platform(format!("Failed to post status: {}", error_text)));
        }

        Ok(())
    }

    async fn fetch_file(&self, repo: &RepoRef, path: &str) -> Result<Vec<u8>> {
        let Some(ref token) = self.config.api_token else {
            return Err(RsrError::Config("API token required".to_string()));
        };

        let branch = repo.branch.as_deref().unwrap_or("HEAD");
        let url = format!(
            "{}/repositories/{}/{}/src/{}/{}",
            self.api_url, repo.owner, repo.repo, branch, path
        );

        let response = self.client
            .get(&url)
            .header("Authorization", format!("Bearer {}", token))
            .send()
            .await?;

        if response.status() == reqwest::StatusCode::NOT_FOUND {
            return Err(RsrError::RepoNotFound {
                owner: repo.owner.clone(),
                repo: repo.repo.clone(),
            });
        }

        Ok(response.bytes().await?.to_vec())
    }

    async fn list_files(&self, repo: &RepoRef, path: Option<&str>) -> Result<Vec<String>> {
        let Some(ref token) = self.config.api_token else {
            return Err(RsrError::Config("API token required".to_string()));
        };

        let branch = repo.branch.as_deref().unwrap_or("HEAD");
        let base_path = path.unwrap_or("");
        let url = format!(
            "{}/repositories/{}/{}/src/{}/{}",
            self.api_url, repo.owner, repo.repo, branch, base_path
        );

        let response = self.client
            .get(&url)
            .header("Authorization", format!("Bearer {}", token))
            .send()
            .await?;

        let json: serde_json::Value = response.json().await?;

        let files: Vec<String> = json["values"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .filter_map(|item| item["path"].as_str().map(String::from))
                    .collect()
            })
            .unwrap_or_default();

        Ok(files)
    }

    async fn get_metadata(&self, repo: &RepoRef) -> Result<RepoMetadata> {
        let Some(ref token) = self.config.api_token else {
            return Err(RsrError::Config("API token required".to_string()));
        };

        let url = format!(
            "{}/repositories/{}/{}",
            self.api_url, repo.owner, repo.repo
        );

        let response = self.client
            .get(&url)
            .header("Authorization", format!("Bearer {}", token))
            .send()
            .await?;

        let json: serde_json::Value = response.json().await?;

        Ok(RepoMetadata {
            default_branch: json["mainbranch"]["name"].as_str().unwrap_or("main").to_string(),
            description: json["description"].as_str().map(String::from),
            has_issues: json["has_issues"].as_bool().unwrap_or(false),
            has_wiki: json["has_wiki"].as_bool().unwrap_or(false),
            has_pages: false, // Bitbucket doesn't have pages
            has_ci: false, // Would need to check pipelines config
            has_branch_protection: false,
            has_security_policy: false,
            open_issues_count: 0, // Would need separate API call
            stargazers_count: 0, // Bitbucket doesn't show stars
            forks_count: json["forks_count"].as_u64().unwrap_or(0) as u32,
            license: None,
            topics: Vec::new(), // Bitbucket uses "project" instead of topics
            last_push: json["updated_on"]
                .as_str()
                .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
                .map(|dt| dt.with_timezone(&chrono::Utc)),
        })
    }
}

// Event parsing helpers

fn parse_user(user: &Value) -> User {
    User {
        id: text(&user["uuid"]),
        username: user["nickname"]
            .as_str()
            .or_else(|| user["display_name"].as_str())
            .unwrap_or_default()
            .to_string(),
        email: None,
        avatar_url: user["links"]["avatar"]["href"].as_str().map(String::from),
    }
}

fn parse_push(json: &Value) -> Result<RepoEvent> {
    let (repo_owner, repo_name) = split_path(&json["repository"]["full_name"])?;
    // One push can move several refs. An event describes one, so use the first.
    let change = &json["push"]["changes"][0];
    let commits = change["commits"].as_array().into_iter().flatten();
    // A deleted branch has no "new" side.
    let branch = change["new"]["name"]
        .as_str()
        .or_else(|| change["old"]["name"].as_str())
        .unwrap_or_default();

    Ok(RepoEvent::Push(PushEvent {
        repo_owner,
        repo_name,
        branch: branch.to_string(),
        before: text(&change["old"]["target"]["hash"]),
        after: text(&change["new"]["target"]["hash"]),
        commits: commits
            .map(|c| Commit {
                sha: text(&c["hash"]),
                message: text(&c["message"]),
                author: parse_user(&c["author"]["user"]),
                timestamp: text(&c["date"]),
                // Bitbucket does not list the files.
                added: vec![],
                modified: vec![],
                removed: vec![],
            })
            .collect(),
        pusher: parse_user(&json["actor"]),
    }))
}

fn parse_pull_request(json: &Value, action: PullRequestAction) -> Result<RepoEvent> {
    let (repo_owner, repo_name) = split_path(&json["repository"]["full_name"])?;
    let pr = &json["pullrequest"];

    Ok(RepoEvent::PullRequest(PullRequestEvent {
        repo_owner,
        repo_name,
        action,
        number: pr["id"].as_u64().unwrap_or(0),
        title: text(&pr["title"]),
        body: pr["description"].as_str().map(String::from),
        source_branch: text(&pr["source"]["branch"]["name"]),
        target_branch: text(&pr["destination"]["branch"]["name"]),
        author: parse_user(&pr["author"]),
        draft: pr["draft"].as_bool().unwrap_or(false),
    }))
}

// SPDX-License-Identifier: MPL-2.0
// Copyright (c) Jonathan D.A. Jewell <j.d.a.jewell@open.ac.uk>
//! GitLab platform adapter
//!
//! Supports both GitLab.com and self-hosted GitLab instances.

use super::payload::{split_path, text, texts, unsupported};
use super::{signature, AdapterConfig, Headers, PlatformAdapter, RepoMetadata};
use crate::events::*;
use crate::{ComplianceStatus, RepoRef, Result, RsrError};
use async_trait::async_trait;
use serde_json::Value;

const DEFAULT_API_URL: &str = "https://gitlab.com/api/v4";

pub struct GitLabAdapter {
    config: AdapterConfig,
    client: reqwest::Client,
    api_url: String,
}

impl GitLabAdapter {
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
impl PlatformAdapter for GitLabAdapter {
    fn platform_id(&self) -> &'static str {
        "gitlab"
    }

    fn verify_webhook(&self, _payload: &[u8], headers: &Headers) -> Result<bool> {
        // GitLab sends the shared secret itself; it does not sign the body.
        let secret = signature::secret(&self.config)?;
        let token = signature::header(headers, "x-gitlab-token")?;
        Ok(signature::verify_token(secret, token))
    }

    fn parse_webhook(&self, payload: &[u8], headers: &Headers) -> Result<RepoEvent> {
        let event_type = headers
            .get("x-gitlab-event")
            .ok_or_else(|| RsrError::Platform("Missing X-Gitlab-Event header".to_string()))?;

        let json: serde_json::Value = serde_json::from_slice(payload)?;

        match event_type.as_str() {
            "Push Hook" => parse_push(&json),
            "Merge Request Hook" => parse_merge_request(&json),
            "Issue Hook" => parse_issue(&json),
            other => unsupported(other),
        }
    }

    async fn post_status(&self, repo: &RepoRef, commit_sha: &str, status: &ComplianceStatus) -> Result<()> {
        let Some(ref token) = self.config.api_token else {
            return Err(RsrError::Config("API token required for posting status".to_string()));
        };

        // GitLab uses project ID in URL, need to encode owner/repo
        let project_path = format!("{}/{}", repo.owner, repo.repo);
        let encoded_path = urlencoding::encode(&project_path);

        let url = format!(
            "{}/projects/{}/statuses/{}",
            self.api_url, encoded_path, commit_sha
        );

        let state = if status.tier >= crate::CertificationTier::Bronze {
            "success"
        } else {
            "failed"
        };

        let body = serde_json::json!({
            "state": state,
            "target_url": format!("https://rsr-certified.dev/report/{}/{}", repo.owner, repo.repo),
            "description": format!("RSR Compliance: {} ({:.0}%)", status.tier.code(), status.score * 100.0),
            "name": "RSR / Compliance Check"
        });

        let response = self.client
            .post(&url)
            .header("PRIVATE-TOKEN", token)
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

        let project_path = format!("{}/{}", repo.owner, repo.repo);
        let encoded_project = urlencoding::encode(&project_path);
        let encoded_path = urlencoding::encode(path);
        let branch = repo.branch.as_deref().unwrap_or("HEAD");

        let url = format!(
            "{}/projects/{}/repository/files/{}/raw?ref={}",
            self.api_url, encoded_project, encoded_path, branch
        );

        let response = self.client
            .get(&url)
            .header("PRIVATE-TOKEN", token)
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

        let project_path = format!("{}/{}", repo.owner, repo.repo);
        let encoded_project = urlencoding::encode(&project_path);
        let branch = repo.branch.as_deref().unwrap_or("HEAD");

        let mut url = format!(
            "{}/projects/{}/repository/tree?ref={}",
            self.api_url, encoded_project, branch
        );

        if let Some(p) = path {
            url.push_str(&format!("&path={}", urlencoding::encode(p)));
        }

        let response = self.client
            .get(&url)
            .header("PRIVATE-TOKEN", token)
            .send()
            .await?;

        let json: serde_json::Value = response.json().await?;

        let files: Vec<String> = json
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

        let project_path = format!("{}/{}", repo.owner, repo.repo);
        let encoded_project = urlencoding::encode(&project_path);

        let url = format!("{}/projects/{}", self.api_url, encoded_project);

        let response = self.client
            .get(&url)
            .header("PRIVATE-TOKEN", token)
            .send()
            .await?;

        let json: serde_json::Value = response.json().await?;

        Ok(RepoMetadata {
            default_branch: json["default_branch"].as_str().unwrap_or("main").to_string(),
            description: json["description"].as_str().map(String::from),
            has_issues: json["issues_enabled"].as_bool().unwrap_or(false),
            has_wiki: json["wiki_enabled"].as_bool().unwrap_or(false),
            has_pages: json["pages_access_level"].as_str() == Some("enabled"),
            has_ci: true, // GitLab CI is built-in
            has_branch_protection: false, // Would need separate API call
            has_security_policy: false,
            open_issues_count: json["open_issues_count"].as_u64().unwrap_or(0) as u32,
            stargazers_count: json["star_count"].as_u64().unwrap_or(0) as u32,
            forks_count: json["forks_count"].as_u64().unwrap_or(0) as u32,
            license: None, // Would need separate API call
            topics: json["topics"]
                .as_array()
                .map(|arr| arr.iter().filter_map(|v| v.as_str().map(String::from)).collect())
                .unwrap_or_default(),
            last_push: json["last_activity_at"]
                .as_str()
                .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
                .map(|dt| dt.with_timezone(&chrono::Utc)),
        })
    }
}

// Event parsing helpers

/// The author of the merge request or issue that an event is about.
///
/// "user" is whoever caused the event, and only the author's ID is given, so
/// the profile is filled in only when they are the same person.
fn author(json: &Value) -> User {
    let id = json["object_attributes"]["author_id"].as_u64();
    let user = &json["user"];
    let mut author = User {
        id: id.map(|n| n.to_string()).unwrap_or_default(),
        username: String::new(),
        email: None,
        avatar_url: None,
    };
    if id.is_some() && user["id"].as_u64() == id {
        author.username = text(&user["username"]);
        author.avatar_url = user["avatar_url"].as_str().map(String::from);
    }
    author
}

fn parse_push(json: &Value) -> Result<RepoEvent> {
    let (repo_owner, repo_name) = split_path(&json["project"]["path_with_namespace"])?;
    let commits = json["commits"].as_array().into_iter().flatten();

    Ok(RepoEvent::Push(PushEvent {
        repo_owner,
        repo_name,
        branch: text(&json["ref"]).replace("refs/heads/", ""),
        before: text(&json["before"]),
        after: text(&json["after"]),
        commits: commits
            .map(|c| Commit {
                sha: text(&c["id"]),
                message: text(&c["message"]),
                author: User {
                    // GitLab gives a commit author's name, not an account.
                    id: String::new(),
                    username: text(&c["author"]["name"]),
                    email: c["author"]["email"].as_str().map(String::from),
                    avatar_url: None,
                },
                timestamp: text(&c["timestamp"]),
                added: texts(&c["added"]),
                modified: texts(&c["modified"]),
                removed: texts(&c["removed"]),
            })
            .collect(),
        pusher: User {
            id: json["user_id"].as_u64().map(|n| n.to_string()).unwrap_or_default(),
            username: text(&json["user_username"]),
            email: json["user_email"].as_str().map(String::from),
            avatar_url: json["user_avatar"].as_str().map(String::from),
        },
    }))
}

fn parse_merge_request(json: &Value) -> Result<RepoEvent> {
    let (repo_owner, repo_name) = split_path(&json["project"]["path_with_namespace"])?;
    let mr = &json["object_attributes"];

    Ok(RepoEvent::PullRequest(PullRequestEvent {
        repo_owner,
        repo_name,
        action: match mr["action"].as_str().unwrap_or_default() {
            "open" => PullRequestAction::Opened,
            "close" => PullRequestAction::Closed,
            "reopen" => PullRequestAction::Reopened,
            "merge" => PullRequestAction::Merged,
            // An update carries "oldrev" only when it brings new commits.
            "update" if mr["oldrev"].is_string() => PullRequestAction::Synchronize,
            _ => PullRequestAction::Edited,
        },
        number: mr["iid"].as_u64().unwrap_or(0),
        title: text(&mr["title"]),
        body: mr["description"].as_str().map(String::from),
        source_branch: text(&mr["source_branch"]),
        target_branch: text(&mr["target_branch"]),
        author: author(json),
        draft: mr["draft"]
            .as_bool()
            .or_else(|| mr["work_in_progress"].as_bool())
            .unwrap_or(false),
    }))
}

fn parse_issue(json: &Value) -> Result<RepoEvent> {
    let (repo_owner, repo_name) = split_path(&json["project"]["path_with_namespace"])?;
    let issue = &json["object_attributes"];
    let labels = json["labels"].as_array().into_iter().flatten();

    Ok(RepoEvent::Issue(IssueEvent {
        repo_owner,
        repo_name,
        action: match issue["action"].as_str().unwrap_or_default() {
            "open" => IssueAction::Opened,
            "close" => IssueAction::Closed,
            "reopen" => IssueAction::Reopened,
            _ => IssueAction::Edited,
        },
        number: issue["iid"].as_u64().unwrap_or(0),
        title: text(&issue["title"]),
        body: issue["description"].as_str().map(String::from),
        author: author(json),
        labels: labels.map(|l| text(&l["title"])).collect(),
    }))
}

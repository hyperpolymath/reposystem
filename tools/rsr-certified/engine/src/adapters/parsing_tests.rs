// SPDX-License-Identifier: MPL-2.0
// Copyright (c) Jonathan D.A. Jewell <j.d.a.jewell@open.ac.uk>
//! Webhook parsing tests, on payloads cut down to the fields that are read

use super::{AdapterConfig, AdapterFactory, Headers};
use crate::events::*;
use serde_json::{json, Value};

fn parse(platform: &str, header: &str, event: &str, payload: &Value) -> crate::Result<RepoEvent> {
    AdapterFactory::create(platform, AdapterConfig::new())
        .unwrap()
        .parse_webhook(
            payload.to_string().as_bytes(),
            &Headers::from([(header.to_string(), event.to_string())]),
        )
}

fn push(platform: &str, header: &str, event: &str, payload: &Value) -> PushEvent {
    match parse(platform, header, event, payload).unwrap() {
        RepoEvent::Push(push) => push,
        other => panic!("not a push: {other:?}"),
    }
}

fn pull(platform: &str, header: &str, event: &str, payload: &Value) -> PullRequestEvent {
    match parse(platform, header, event, payload).unwrap() {
        RepoEvent::PullRequest(pull) => pull,
        other => panic!("not a pull request: {other:?}"),
    }
}

#[test]
fn gitea_push_and_pull_request() {
    let repository = json!({"name": "r", "owner": {"login": "o"}});
    let payload = json!({
        "ref": "refs/heads/feature/x", "before": "a", "after": "b",
        "repository": repository,
        "pusher": {"id": 1, "login": "alex", "email": "alex@example.org"},
        "commits": [{"id": "b", "message": "m", "added": ["f"],
                     "author": {"name": "Alex", "username": "alex"}}]
    });
    for platform in ["gitea", "forgejo"] {
        let event = push(platform, "x-gitea-event", "push", &payload);
        assert_eq!((event.repo_owner.as_str(), event.repo_name.as_str()), ("o", "r"));
        assert_eq!(event.branch, "feature/x");
        assert_eq!(event.pusher.username, "alex");
        assert_eq!(event.commits[0].added, ["f"]);
    }

    let payload = json!({
        "action": "synchronized", "repository": repository,
        "pull_request": {"number": 7, "title": "t", "user": {"id": 1, "login": "alex"},
                         "head": {"ref": "x"}, "base": {"ref": "main"}}
    });
    let event = pull("gitea", "x-gitea-event", "pull_request", &payload);
    assert!(matches!(event.action, PullRequestAction::Synchronize));
    assert_eq!((event.number, event.target_branch.as_str()), (7, "main"));
}

#[test]
fn gitlab_push_merge_request_and_issue() {
    let project = json!({"path_with_namespace": "group/sub/r"});
    let payload = json!({
        "object_kind": "push", "ref": "refs/heads/main", "before": "a", "after": "b",
        "user_id": 4, "user_username": "alex", "project": project,
        "commits": [{"id": "b", "message": "m", "modified": ["f"],
                     "author": {"name": "Alex", "email": "alex@example.org"}}]
    });
    let event = push("gitlab", "x-gitlab-event", "Push Hook", &payload);
    assert_eq!((event.repo_owner.as_str(), event.repo_name.as_str()), ("group/sub", "r"));
    assert_eq!((event.branch.as_str(), event.after.as_str()), ("main", "b"));
    assert_eq!((event.pusher.id.as_str(), event.pusher.username.as_str()), ("4", "alex"));
    assert_eq!(event.commits[0].modified, ["f"]);

    let merge_request = |attributes: Value| {
        let payload = json!({
            "project": project, "user": {"id": 4, "username": "alex"},
            "object_attributes": attributes
        });
        pull("gitlab", "x-gitlab-event", "Merge Request Hook", &payload)
    };
    let event = merge_request(json!({
        "iid": 3, "title": "t", "action": "merge", "author_id": 8, "source_branch": "x",
        "target_branch": "main", "draft": false
    }));
    assert!(matches!(event.action, PullRequestAction::Merged));
    assert_eq!((event.number, event.source_branch.as_str()), (3, "x"));
    // Merged by user 4, but written by user 8, whose name is not given.
    assert_eq!((event.author.id.as_str(), event.author.username.as_str()), ("8", ""));
    let event = merge_request(json!({"action": "update", "oldrev": "a"}));
    assert!(matches!(event.action, PullRequestAction::Synchronize));
    let event = merge_request(json!({"action": "update", "work_in_progress": true}));
    assert!(matches!(event.action, PullRequestAction::Edited) && event.draft);

    let payload = json!({
        "project": project, "user": {"id": 4, "username": "alex"}, "labels": [{"title": "bug"}],
        "object_attributes": {"iid": 9, "title": "t", "action": "open", "author_id": 4}
    });
    match parse("gitlab", "x-gitlab-event", "Issue Hook", &payload).unwrap() {
        RepoEvent::Issue(issue) => {
            assert!(matches!(issue.action, IssueAction::Opened));
            assert_eq!((issue.author.id.as_str(), issue.author.username.as_str()), ("4", "alex"));
            assert_eq!((issue.number, issue.labels), (9, vec!["bug".to_string()]));
        }
        other => panic!("not an issue: {other:?}"),
    }
}

#[test]
fn bitbucket_push_and_pull_request() {
    let repository = json!({"full_name": "team/r"});
    let actor = json!({"uuid": "{1}", "nickname": "alex"});
    let side = |hash: &str| json!({"name": "main", "target": {"hash": hash}});
    let pushed = |change: Value| {
        let payload = json!({
            "repository": repository, "actor": actor, "push": {"changes": [change]}
        });
        push("bitbucket", "x-event-key", "repo:push", &payload)
    };
    let event = pushed(json!({
        "old": side("a"), "new": side("b"),
        "commits": [{"hash": "b", "message": "m", "author": {"user": actor}}]
    }));
    assert_eq!((event.repo_owner.as_str(), event.repo_name.as_str()), ("team", "r"));
    assert_eq!((event.before.as_str(), event.after.as_str()), ("a", "b"));
    assert_eq!(event.commits[0].author.username, "alex");
    // A deleted branch.
    let event = pushed(json!({"old": side("a"), "new": null}));
    assert_eq!((event.branch.as_str(), event.after.as_str()), ("main", ""));

    let payload = json!({
        "repository": repository, "actor": actor,
        "pullrequest": {"id": 5, "title": "t", "author": actor,
                        "source": {"branch": {"name": "x"}},
                        "destination": {"branch": {"name": "main"}}}
    });
    let event = pull("bitbucket", "x-event-key", "pullrequest:fulfilled", &payload);
    assert!(matches!(event.action, PullRequestAction::Merged));
    assert_eq!((event.number, event.source_branch.as_str()), (5, "x"));
}

#[test]
fn unknown_events_and_bad_payloads_are_errors() {
    for (platform, header, known) in [
        ("github", "x-github-event", "push"),
        ("gitea", "x-gitea-event", "push"),
        ("gitlab", "x-gitlab-event", "Push Hook"),
        ("bitbucket", "x-event-key", "repo:push"),
    ] {
        assert!(parse(platform, header, "nonsense", &json!({})).is_err());
        assert!(parse(platform, "other", known, &json!({})).is_err());
        let adapter = AdapterFactory::create(platform, AdapterConfig::new()).unwrap();
        let headers = Headers::from([(header.to_string(), known.to_string())]);
        assert!(adapter.parse_webhook(b"not json", &headers).is_err());
    }
    // GitLab and Bitbucket payloads must name a repository.
    assert!(parse("gitlab", "x-gitlab-event", "Push Hook", &json!({})).is_err());
    assert!(parse("bitbucket", "x-event-key", "repo:push", &json!({})).is_err());
}

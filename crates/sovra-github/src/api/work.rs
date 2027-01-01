//! The rest of a full GitHub day: what needs the person, a repository's branches,
//! history, releases and automatic checks, code search, and the changes people
//! make every day (labels, assignees, branches, pull requests, reviews, closing,
//! merging, editing a file).
//!
//! The runtime has already shown the Allow card for the changes that need one
//! (`GitHubImpact::NeedsYourOk`); this module only performs and reports them.

use base64::Engine as _;
use reqwest::Method;
use serde_json::{Value, json};
use sovra_core::github::{GitHubRequest, MergeMethod, RepoName, UNTRUSTED, clip_text};

use super::{
    Api, BODY_CHARS, PREVIEW_CHARS, Result, TITLE_CHARS, WRITE_BODY_CHARS, one_line, text,
};
use crate::http::CallError;

pub(super) async fn call(api: &Api<'_>, request: GitHubRequest) -> Result<Value> {
    match request {
        GitHubRequest::SearchCode { query, limit } => {
            let found = api
                .get(
                    api.url(&["search", "code"])?,
                    &[("q", query), ("per_page", limit.to_string())],
                )
                .await?;
            Ok(code_results(&found))
        }
        GitHubRequest::Notifications {
            include_read,
            limit,
        } => {
            let found = api
                .get(
                    api.url(&["notifications"])?,
                    &[
                        ("all", include_read.to_string()),
                        ("per_page", limit.to_string()),
                    ],
                )
                .await?;
            Ok(notifications(&found))
        }
        GitHubRequest::RepoOverview { repo } => {
            let found = api.get(api.repo_url(&repo, &[])?, &[]).await?;
            Ok(overview(&found))
        }
        GitHubRequest::ListBranches { repo, limit } => {
            let found = api
                .get(
                    api.repo_url(&repo, &["branches"])?,
                    &[("per_page", limit.to_string())],
                )
                .await?;
            Ok(branches(&repo, &found))
        }
        GitHubRequest::ListCommits {
            repo,
            reference,
            path,
            limit,
        } => {
            let mut query = vec![("per_page", limit.to_string())];
            if let Some(reference) = reference {
                query.push(("sha", reference));
            }
            if !path.is_empty() {
                query.push(("path", path));
            }
            let found = api.get(api.repo_url(&repo, &["commits"])?, &query).await?;
            Ok(commits(&repo, &found))
        }
        GitHubRequest::ListReleases { repo, limit } => {
            let found = api
                .get(
                    api.repo_url(&repo, &["releases"])?,
                    &[("per_page", limit.to_string())],
                )
                .await?;
            Ok(releases(&repo, &found))
        }
        GitHubRequest::ListWorkflowRuns {
            repo,
            branch,
            limit,
        } => {
            let mut query = vec![("per_page", limit.to_string())];
            if let Some(branch) = branch {
                query.push(("branch", branch));
            }
            let found = api
                .get(api.repo_url(&repo, &["actions", "runs"])?, &query)
                .await?;
            Ok(workflow_runs(&repo, &found))
        }
        GitHubRequest::ListPullRequests {
            repo,
            branch,
            limit,
        } => {
            let mut query = vec![
                ("state", "open".to_owned()),
                ("per_page", limit.clamp(1, 100).to_string()),
            ];
            if let Some(branch) = branch {
                // GitHub wants the branch with the account it lives under.
                query.push(("head", format!("{}:{branch}", repo.owner)));
            }
            let found = api.get(api.repo_url(&repo, &["pulls"])?, &query).await?;
            Ok(super::pull_requests(&repo, &found))
        }
        GitHubRequest::Label {
            repo,
            number,
            add,
            remove,
        } => {
            let number_text = number.to_string();
            let mut labels = Value::Null;
            if !add.is_empty() {
                labels = api
                    .post(
                        api.repo_url(&repo, &["issues", &number_text, "labels"])?,
                        &json!({ "labels": add }),
                    )
                    .await?;
            }
            for label in &remove {
                match api
                    .send(
                        Method::DELETE,
                        api.repo_url(&repo, &["issues", &number_text, "labels", label])?,
                        None,
                    )
                    .await
                {
                    Ok(left) => labels = left,
                    // Already not there: the person's wish holds.
                    Err(CallError::NotFound) => {}
                    Err(error) => return Err(error),
                }
            }
            if labels.is_null() {
                labels = api
                    .get(
                        api.repo_url(&repo, &["issues", &number_text, "labels"])?,
                        &[],
                    )
                    .await?;
            }
            Ok(json!({
                "ok": true,
                "repo": repo.full(),
                "number": number,
                "labels_now": label_names(&labels),
                "url": issue_url(&repo, number),
            }))
        }
        GitHubRequest::Assign {
            repo,
            number,
            people,
        } => {
            let issue = api
                .post(
                    api.repo_url(&repo, &["issues", &number.to_string(), "assignees"])?,
                    &json!({ "assignees": people }),
                )
                .await?;
            Ok(assigned(&repo, number, &people, &issue))
        }
        GitHubRequest::CreateBranch { repo, branch, from } => {
            let from = match from {
                Some(from) => from,
                None => default_branch(api, &repo).await?,
            };
            let mut segments = vec!["git", "ref", "heads"];
            segments.extend(from.split('/'));
            let head = api.get(api.repo_url(&repo, &segments)?, &[]).await?;
            let sha = commit_id(&head["object"]["sha"])?;
            api.post(
                api.repo_url(&repo, &["git", "refs"])?,
                &json!({ "ref": format!("refs/heads/{branch}"), "sha": sha }),
            )
            .await?;
            Ok(json!({
                "ok": true,
                "repo": repo.full(),
                "branch": branch,
                "started_from": from,
                "url": format!("https://github.com/{}/tree/{branch}", repo.full()),
            }))
        }
        GitHubRequest::CreatePullRequest {
            repo,
            title,
            body,
            from_branch,
            into_branch,
            draft,
        } => {
            let into = match into_branch {
                Some(into) => into,
                None => default_branch(api, &repo).await?,
            };
            let created = api
                .post(
                    api.repo_url(&repo, &["pulls"])?,
                    &json!({
                        "title": clip_text(&one_line(&title), TITLE_CHARS),
                        "body": clip_text(&body, WRITE_BODY_CHARS),
                        "head": from_branch,
                        "base": into,
                        "draft": draft,
                    }),
                )
                .await?;
            Ok(json!({
                "ok": true,
                "repo": repo.full(),
                "number": created["number"],
                "from_branch": from_branch,
                "into_branch": into,
                "draft": draft,
                "url": created["html_url"],
            }))
        }
        GitHubRequest::MarkNotificationsRead => {
            api.send(Method::PUT, api.url(&["notifications"])?, Some(&json!({})))
                .await?;
            Ok(json!({ "ok": true, "marked_read": true }))
        }
        GitHubRequest::SetOpen { repo, number, open } => {
            let issue = api
                .send(
                    Method::PATCH,
                    api.repo_url(&repo, &["issues", &number.to_string()])?,
                    Some(&json!({ "state": if open { "open" } else { "closed" } })),
                )
                .await?;
            Ok(json!({
                "ok": true,
                "repo": repo.full(),
                "number": number,
                "state_now": issue["state"],
                "url": issue["html_url"],
            }))
        }
        GitHubRequest::Review {
            repo,
            number,
            verdict,
            body,
        } => {
            let mut review = json!({ "event": verdict.api_name() });
            if !body.trim().is_empty() {
                review["body"] = Value::String(clip_text(&body, WRITE_BODY_CHARS));
            }
            let created = api
                .post(
                    api.repo_url(&repo, &["pulls", &number.to_string(), "reviews"])?,
                    &review,
                )
                .await?;
            Ok(json!({
                "ok": true,
                "repo": repo.full(),
                "number": number,
                "review": created["state"],
                "url": created["html_url"],
            }))
        }
        GitHubRequest::Merge {
            repo,
            number,
            method,
            head,
        } => {
            let merged = api
                .send(
                    Method::PUT,
                    api.repo_url(&repo, &["pulls", &number.to_string(), "merge"])?,
                    Some(&merge_body(method, head.as_deref())?),
                )
                .await?;
            Ok(json!({
                "ok": merged["merged"].as_bool().unwrap_or(false),
                "repo": repo.full(),
                "number": number,
                "merged": merged["merged"],
                "commit": merged["sha"],
                "url": format!("https://github.com/{}/pull/{number}", repo.full()),
            }))
        }
        GitHubRequest::WriteFile {
            repo,
            path,
            branch,
            content,
            message,
        } => {
            let mut segments = vec!["contents"];
            segments.extend(path.split('/'));
            let url = api.repo_url(&repo, &segments)?;
            let query: Vec<(&str, String)> = branch
                .iter()
                .map(|branch| ("ref", branch.clone()))
                .collect();
            // Replacing a file needs the id of the version being replaced; a new
            // file has none.
            let existing = match api.get(url.clone(), &query).await {
                Ok(found) if text(&found["type"]) == "file" => Some(commit_id(&found["sha"])?),
                Ok(_) => {
                    return Err(CallError::Failed(
                        "That path is a folder, not a file.".into(),
                    ));
                }
                Err(CallError::NotFound) => None,
                Err(error) => return Err(error),
            };
            let mut body = json!({
                "message": clip_text(&one_line(&message), TITLE_CHARS),
                "content": base64::engine::general_purpose::STANDARD.encode(content.as_bytes()),
            });
            if let Some(branch) = &branch {
                body["branch"] = Value::String(branch.clone());
            }
            if let Some(sha) = &existing {
                body["sha"] = Value::String(sha.clone());
            }
            let written = api.send(Method::PUT, url, Some(&body)).await?;
            Ok(json!({
                "ok": true,
                "repo": repo.full(),
                "path": path,
                "new_file": existing.is_none(),
                "commit": written["commit"]["sha"],
                "url": written["content"]["html_url"],
            }))
        }
        GitHubRequest::ListRepositories { .. }
        | GitHubRequest::Search { .. }
        | GitHubRequest::ReadIssue { .. }
        | GitHubRequest::ReadPullRequest { .. }
        | GitHubRequest::ReadFile { .. }
        | GitHubRequest::CreateIssue { .. }
        | GitHubRequest::Comment { .. } => Err(CallError::Failed(
            "Sovra sent that GitHub request the wrong way.".into(),
        )),
    }
}

async fn default_branch(api: &Api<'_>, repo: &RepoName) -> Result<String> {
    let found = api.get(api.repo_url(repo, &[])?, &[]).await?;
    let branch = text(&found["default_branch"]);
    if branch.is_empty() {
        Err(CallError::Failed(
            "GitHub didn't say which branch is the main one.".into(),
        ))
    } else {
        Ok(branch.to_owned())
    }
}

/// What a merge sends. With `head`, GitHub merges only while the pull request
/// still ends at that commit and refuses (409) when something was pushed since.
fn merge_body(method: MergeMethod, head: Option<&str>) -> Result<Value> {
    let mut body = json!({ "merge_method": method.api_name() });
    if let Some(head) = head {
        body["sha"] = Value::String(commit_id(&Value::String(head.to_owned()))?);
    }
    Ok(body)
}

/// Only an id GitHub sent goes back into a request, and only when it looks like one.
fn commit_id(value: &Value) -> Result<String> {
    let id = text(value);
    if (7..=64).contains(&id.len()) && id.chars().all(|c| c.is_ascii_hexdigit()) {
        Ok(id.to_owned())
    } else {
        Err(CallError::Failed(
            "GitHub sent an answer Sovra couldn't read.".into(),
        ))
    }
}

fn items(value: &Value) -> &[Value] {
    value.as_array().map(Vec::as_slice).unwrap_or_default()
}

fn issue_url(repo: &RepoName, number: u64) -> String {
    format!("https://github.com/{}/issues/{number}", repo.full())
}

fn first_line(text_value: &Value) -> String {
    clip_text(
        text(text_value).lines().next().unwrap_or_default(),
        PREVIEW_CHARS,
    )
}

fn label_names(labels: &Value) -> Vec<String> {
    items(labels)
        .iter()
        .map(|label| text(&label["name"]).to_owned())
        .collect()
}

pub(crate) fn code_results(found: &Value) -> Value {
    let results: Vec<Value> = items(&found["items"])
        .iter()
        .map(|item| {
            json!({
                "repo": item["repository"]["full_name"],
                "path": item["path"],
                "url": item["html_url"],
            })
        })
        .collect();
    json!({
        "ok": true,
        "total": found["total_count"],
        "results": results,
        "note": "Read a file with github_read_file to see the matching lines.",
    })
}

/// GitHub's reason codes, in words.
fn reason(code: &str) -> &'static str {
    match code {
        "review_requested" => "someone asked for your review",
        "mention" | "team_mention" => "you were mentioned",
        "assign" => "it was given to you",
        "author" => "you opened it",
        "comment" => "you commented on it",
        "ci_activity" => "an automatic check finished",
        "state_change" => "it was closed, reopened or merged",
        "security_alert" => "a security warning",
        "approval_requested" => "a run is waiting for your approval",
        "invitation" => "an invitation",
        "manual" | "subscribed" => "you follow it",
        _ => "an update",
    }
}

pub(crate) fn notifications(found: &Value) -> Value {
    let shown: Vec<Value> = items(found)
        .iter()
        .map(|thread| {
            let api_url = text(&thread["subject"]["url"]);
            let number = api_url
                .rsplit('/')
                .next()
                .and_then(|last| last.parse::<u64>().ok());
            json!({
                "repo": thread["repository"]["full_name"],
                "kind": thread["subject"]["type"],
                "number": number,
                "title": thread["subject"]["title"],
                "why": reason(text(&thread["reason"])),
                "unread": thread["unread"],
                "updated": thread["updated_at"],
            })
        })
        .collect();
    json!({
        "ok": true,
        "untrusted": UNTRUSTED,
        "count": shown.len(),
        "notifications": shown,
    })
}

pub(crate) fn overview(repo: &Value) -> Value {
    json!({
        "ok": true,
        "repo": repo["full_name"],
        "untrusted": UNTRUSTED,
        "description": clip_text(text(&repo["description"]), PREVIEW_CHARS),
        "private": repo["private"],
        "archived": repo["archived"],
        "main_branch": repo["default_branch"],
        "language": repo["language"],
        "topics": repo["topics"],
        "stars": repo["stargazers_count"],
        "forks": repo["forks_count"],
        "open_issues_and_pull_requests": repo["open_issues_count"],
        "licence": repo["license"]["spdx_id"],
        "website": repo["homepage"],
        "last_changed": repo["pushed_at"],
        "url": repo["html_url"],
        "you_can_change_it": repo["permissions"]["push"],
    })
}

pub(crate) fn branches(repo: &RepoName, found: &Value) -> Value {
    let listed: Vec<Value> = items(found)
        .iter()
        .map(|branch| {
            json!({
                "name": branch["name"],
                "protected": branch["protected"],
            })
        })
        .collect();
    json!({ "ok": true, "repo": repo.full(), "branches": listed })
}

pub(crate) fn commits(repo: &RepoName, found: &Value) -> Value {
    let listed: Vec<Value> = items(found)
        .iter()
        .map(|commit| {
            let id = text(&commit["sha"]);
            json!({
                "id": id.get(..7).unwrap_or(id),
                "what": first_line(&commit["commit"]["message"]),
                "by": commit["author"]["login"]
                    .as_str()
                    .or(commit["commit"]["author"]["name"].as_str()),
                "when": commit["commit"]["author"]["date"],
                "url": commit["html_url"],
            })
        })
        .collect();
    json!({
        "ok": true,
        "repo": repo.full(),
        "untrusted": UNTRUSTED,
        "commits": listed,
    })
}

pub(crate) fn releases(repo: &RepoName, found: &Value) -> Value {
    let listed: Vec<Value> = items(found)
        .iter()
        .map(|release| {
            json!({
                "version": release["tag_name"],
                "name": release["name"],
                "draft": release["draft"],
                "prerelease": release["prerelease"],
                "published": release["published_at"],
                "notes": clip_text(text(&release["body"]), BODY_CHARS / 4),
                "url": release["html_url"],
            })
        })
        .collect();
    json!({
        "ok": true,
        "repo": repo.full(),
        "untrusted": UNTRUSTED,
        "releases": listed,
    })
}

pub(crate) fn workflow_runs(repo: &RepoName, found: &Value) -> Value {
    let listed: Vec<Value> = items(&found["workflow_runs"])
        .iter()
        .map(|run| {
            let result = match (text(&run["status"]), text(&run["conclusion"])) {
                ("completed", "success") => "passed",
                ("completed", "failure" | "timed_out" | "startup_failure") => "failed",
                ("completed", "cancelled") => "cancelled",
                ("completed", "skipped" | "neutral") => "skipped",
                ("completed", _) => "finished",
                ("queued" | "waiting" | "pending" | "requested", _) => "waiting to start",
                _ => "running",
            };
            json!({
                "check": run["name"],
                "branch": run["head_branch"],
                "started_by": run["event"],
                "result": result,
                "commit": first_line(&run["head_commit"]["message"]),
                "when": run["created_at"],
                "url": run["html_url"],
            })
        })
        .collect();
    json!({
        "ok": true,
        "repo": repo.full(),
        "untrusted": UNTRUSTED,
        "total": found["total_count"],
        "runs": listed,
    })
}

fn assigned(repo: &RepoName, number: u64, asked: &[String], issue: &Value) -> Value {
    let now: Vec<String> = items(&issue["assignees"])
        .iter()
        .map(|person| text(&person["login"]).to_owned())
        .collect();
    // GitHub quietly skips people who can't be given work in this repository.
    let skipped: Vec<&String> = asked
        .iter()
        .filter(|person| !now.iter().any(|login| login.eq_ignore_ascii_case(person)))
        .collect();
    let mut result = json!({
        "ok": true,
        "repo": repo.full(),
        "number": number,
        "assigned_now": now,
        "url": issue["html_url"],
    });
    if !skipped.is_empty() {
        result["not_added"] = json!(skipped);
        result["note"] =
            json!("GitHub only lets people with access to this repository be assigned.");
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn repo() -> RepoName {
        RepoName::parse("octocat/hello").expect("repo")
    }

    #[test]
    fn notifications_say_why_in_words_and_find_the_number() {
        let found = json!([{
            "reason": "review_requested",
            "unread": true,
            "updated_at": "2026-12-01T10:00:00Z",
            "repository": { "full_name": "octocat/hello" },
            "subject": {
                "title": "Fix login",
                "type": "PullRequest",
                "url": "https://api.github.com/repos/octocat/hello/pulls/12"
            }
        }]);
        let shaped = notifications(&found);
        assert_eq!(shaped["count"], 1);
        let first = &shaped["notifications"][0];
        assert_eq!(first["why"], "someone asked for your review");
        assert_eq!(first["number"], 12);
        assert_eq!(first["repo"], "octocat/hello");
        assert_eq!(shaped["untrusted"], UNTRUSTED);
    }

    #[test]
    fn runs_say_passed_or_failed() {
        let found = json!({
            "total_count": 2,
            "workflow_runs": [
                { "name": "CI", "status": "completed", "conclusion": "failure",
                  "head_branch": "main", "head_commit": { "message": "Break it\n\nbody" } },
                { "name": "CI", "status": "in_progress", "conclusion": null }
            ]
        });
        let shaped = workflow_runs(&repo(), &found);
        assert_eq!(shaped["runs"][0]["result"], "failed");
        assert_eq!(shaped["runs"][0]["commit"], "Break it");
        assert_eq!(shaped["runs"][1]["result"], "running");
    }

    #[test]
    fn commits_are_short_and_name_who() {
        let found = json!([{
            "sha": "0123456789abcdef",
            "html_url": "https://github.com/octocat/hello/commit/0123456",
            "author": null,
            "commit": { "message": "Add a thing\nmore", "author": { "name": "Mona", "date": "d" } }
        }]);
        let shaped = commits(&repo(), &found);
        assert_eq!(shaped["commits"][0]["id"], "0123456");
        assert_eq!(shaped["commits"][0]["what"], "Add a thing");
        assert_eq!(shaped["commits"][0]["by"], "Mona");
    }

    #[test]
    fn assigning_someone_without_access_is_reported() {
        let issue = json!({ "assignees": [{ "login": "Mona" }], "html_url": "u" });
        let shaped = assigned(&repo(), 3, &["mona".into(), "stranger".into()], &issue);
        assert_eq!(shaped["assigned_now"], json!(["Mona"]));
        assert_eq!(shaped["not_added"], json!(["stranger"]));
    }

    #[test]
    fn only_hex_ids_from_github_go_back_into_requests() {
        assert_eq!(commit_id(&json!("abc1234")).ok(), Some("abc1234".into()));
        assert!(commit_id(&json!("abc")).is_err());
        assert!(commit_id(&json!("../../x/y/z")).is_err());
        assert!(commit_id(&Value::Null).is_err());
    }

    #[test]
    fn overview_and_code_results_are_compact() {
        let repo_json = json!({
            "full_name": "octocat/hello", "default_branch": "main",
            "description": "x".repeat(2_000), "permissions": { "push": true },
            "license": { "spdx_id": "MIT" }
        });
        let shaped = overview(&repo_json);
        assert_eq!(shaped["main_branch"], "main");
        assert_eq!(shaped["licence"], "MIT");
        assert_eq!(shaped["you_can_change_it"], true);
        let description = text(&shaped["description"]);
        assert!(description.ends_with("[cut short]"), "{description}");
        assert!(description.chars().count() < PREVIEW_CHARS + 20);
        let code = code_results(&json!({
            "total_count": 1,
            "items": [{ "path": "src/a.rs", "html_url": "u",
                        "repository": { "full_name": "octocat/hello" } }]
        }));
        assert_eq!(code["results"][0]["path"], "src/a.rs");
    }

    #[test]
    fn a_merge_names_the_commit_it_was_read_at() {
        let head = "a3f5c1d2e4b6a7980123456789abcdef01234567";
        assert_eq!(
            merge_body(MergeMethod::Merge, Some(head)).expect("a body"),
            json!({ "merge_method": "merge", "sha": head })
        );
        assert_eq!(
            merge_body(MergeMethod::Squash, None).expect("a body"),
            json!({ "merge_method": "squash" })
        );
        // Only a commit id goes back to GitHub.
        assert!(merge_body(MergeMethod::Merge, Some("main")).is_err());
        assert!(merge_body(MergeMethod::Merge, Some("")).is_err());
    }
}

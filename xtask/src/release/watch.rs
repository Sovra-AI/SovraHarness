//! Read-only release readiness checks against GitHub. A prepared changelog entry
//! is not evidence that installers reached people. Only this online check may
//! authorize the scheduled workflow to prepare another release pull request.

use super::*;
use serde_json::Value;

const REPO: &str = "Sovra-AI/SovraHarness";

struct InProgress {
    release_build: bool,
    release_pr: bool,
}

struct Tags {
    next_exists: bool,
    published_is_ancestor: bool,
}

struct Evidence {
    head: String,
    main: String,
    releases: Vec<Value>,
    ci: Vec<Value>,
    in_progress: InProgress,
    tags: Tags,
    feeds_match: bool,
    hold: bool,
    uncommitted: bool,
}

fn readiness(
    status: &Status,
    evidence: &Evidence,
    assets: &[String],
    today: Date,
) -> Result<(), &'static str> {
    if evidence.hold {
        return Err("releases are on hold (RELEASE_HOLD)");
    }
    if evidence.uncommitted {
        return Err("the checkout has uncommitted changes that CI has not checked");
    }
    if evidence.head != evidence.main {
        return Err("this checkout is not the current main commit");
    }
    if evidence.in_progress.release_build || evidence.in_progress.release_pr {
        return Err("a release build or release pull request is already in progress");
    }
    let latest = evidence
        .releases
        .iter()
        .filter(|r| r["draft"] == false && r["prerelease"] == false)
        .filter_map(|r| {
            Some((
                Version::parse(r["tag_name"].as_str()?.strip_prefix('v')?)?,
                r,
            ))
        })
        .max_by_key(|(version, _)| *version);
    let Some((version, release)) = latest else {
        return Err("no published stable release could be verified");
    };
    if version != status.published.version {
        return Err(
            "the recorded version has not been published, or main is behind the published version",
        );
    }
    if evidence.releases.iter().any(|r| r["draft"] == true) || evidence.tags.next_exists {
        return Err("a draft release or the proposed version tag already exists");
    }
    if !evidence.tags.published_is_ancestor {
        return Err("the published tag is not an ancestor of this commit");
    }
    if !complete_assets(release, assets, version) || !evidence.feeds_match {
        return Err(
            "the published executables, installers or update feeds are incomplete or inconsistent",
        );
    }
    // A push to main does not start ci.yml. `cargo xtask ship` is the gate that
    // runs the tests, then bumps and pushes. This watcher still requires a
    // recorded push CI success before it opens its own release pull request,
    // so that path stays held when the only check was local.
    // Use the latest attempt for this exact main SHA, never a green older commit.
    if !evidence.ci.first().is_some_and(|run| {
        run["head_sha"] == evidence.head
            && run["status"] == "completed"
            && run["conclusion"] == "success"
    }) {
        return Err("the latest CI attempt for this exact main commit has not passed");
    }
    let Some(history) = status.history else {
        return Err("the history since the published tag is unavailable");
    };
    if status.waiting == 0 || history.features + history.fixes + history.breaking == 0 {
        return Err(
            "no feature or fix is waiting; documentation alone does not need new downloads",
        );
    }
    if version.major >= 1 && history.breaking > 0 {
        return Err("a breaking change needs the owner's major-version decision");
    }
    let Some(date) = release["published_at"]
        .as_str()
        .and_then(|s| s.get(..10))
        .and_then(Date::parse)
    else {
        return Err("the actual publication date is unavailable");
    };
    let elapsed = today.days() - date.days();
    if elapsed < 1 || (elapsed < DUE_AFTER_DAYS && history.fixes == 0) {
        return Err("not due: fixes are checked daily; feature batches after seven days");
    }
    Ok(())
}

fn complete_assets(release: &Value, required: &[String], version: Version) -> bool {
    let Some(assets) = release["assets"].as_array() else {
        return false;
    };
    !required.is_empty()
        && required.iter().all(|name| {
            let name = name.replace("@VERSION@", &version.to_string());
            assets.iter().any(|asset| {
                asset["name"] == name
                    && asset["state"] == "uploaded"
                    && asset["size"].as_u64().is_some_and(|size| size > 0)
            })
        })
}

fn feed_matches(feed: &Value, version: Version) -> bool {
    let Some(assets) = feed["Assets"].as_array() else {
        return false;
    };
    !assets.is_empty()
        && assets
            .iter()
            .all(|asset| asset["Version"] == version.to_string())
        && assets.iter().any(|asset| {
            asset["Type"] == "Full" && asset["Size"].as_u64().is_some_and(|size| size > 0)
        })
}

/// Read the canonical inventory from the packaging workflow instead of keeping
/// a second list that could silently omit a new platform or package.
fn required_assets(workflow: &str) -> anyhow::Result<Vec<String>> {
    let block = workflow
        .split_once("  RELEASE_ASSETS: >-\n")
        .context("release.yml has no RELEASE_ASSETS inventory")?
        .1;
    let assets: Vec<_> = block
        .lines()
        .take_while(|line| line.starts_with("    "))
        .flat_map(str::split_whitespace)
        .map(str::to_string)
        .collect();
    ensure!(!assets.is_empty(), "the release asset inventory is empty");
    Ok(assets)
}

fn gh(root: &Path, args: &[&str]) -> anyhow::Result<String> {
    let output = Command::new("gh")
        .args(args)
        .current_dir(root)
        .output()
        .context("run GitHub CLI")?;
    ensure!(
        output.status.success(),
        "GitHub query failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).context("GitHub returned non-UTF-8 data")
}

fn api(root: &Path, endpoint: &str, query: &str) -> anyhow::Result<Value> {
    let path = format!("repos/{REPO}/{endpoint}");
    let output = gh(root, &["api", &path, "--paginate", "--jq", query])?;
    flatten_pages(&output)
}

// gh cannot combine --slurp with --jq. Each filtered page is a JSON array;
// decode the stream so checks include every page without loading unused fields.
fn flatten_pages(output: &str) -> anyhow::Result<Value> {
    let mut rows = Vec::new();
    for page in serde_json::Deserializer::from_str(output).into_iter::<Value>() {
        rows.extend(array(page.context("parse GitHub evidence page")?)?);
    }
    Ok(Value::Array(rows))
}

fn array(value: Value) -> anyhow::Result<Vec<Value>> {
    match value {
        Value::Array(values) => Ok(values),
        _ => bail!("GitHub evidence is not an array"),
    }
}

fn git_success(root: &Path, args: &[&str]) -> anyhow::Result<bool> {
    let result = Command::new("git")
        .args(args)
        .current_dir(root)
        .output()
        .context("read release tag")?;
    ensure!(
        matches!(result.status.code(), Some(0 | 1)),
        "git could not verify the release tag"
    );
    Ok(result.status.success())
}

fn collect(root: &Path, status: &Status) -> anyhow::Result<Evidence> {
    let output = Command::new("git")
        .args(["rev-parse", "HEAD"])
        .current_dir(root)
        .output()?;
    ensure!(output.status.success(), "cannot read HEAD");
    let head = String::from_utf8(output.stdout)?.trim().to_string();
    let main = gh(
        root,
        &[
            "api",
            &format!("repos/{REPO}/git/ref/heads/main"),
            "--jq",
            ".object.sha",
        ],
    )?
    .trim()
    .to_string();
    let releases = array(api(
        root,
        "releases?per_page=100",
        "[.[] | {tag_name, draft, prerelease, published_at, assets: [.assets[] | {name, state, size}]}]",
    )?)?;
    let ci = array(api(
        root,
        &format!("actions/workflows/ci.yml/runs?head_sha={head}&event=push&per_page=100"),
        "[.workflow_runs[] | {head_sha, status, conclusion}]",
    )?)?;
    let active_releases = !array(api(
        root,
        "actions/workflows/release.yml/runs?per_page=100",
        "[.workflow_runs[] | select(.status != \"completed\") | {id}]",
    )?)?
    .is_empty();
    let release_pr = !array(api(root, "pulls?state=open&per_page=100", "[.[] | select((.head.ref | startswith(\"release/\") or startswith(\"automation/release-\")) or (.title | test(\"release[:( ]\"; \"i\"))) | {number}]")?)?.is_empty();
    let tag = format!("v{}", status.published.version);
    let tag_exists = git_success(
        root,
        &[
            "show-ref",
            "--verify",
            "--quiet",
            &format!("refs/tags/{tag}"),
        ],
    )?;
    let published_tag_is_ancestor =
        tag_exists && git_success(root, &["merge-base", "--is-ancestor", &tag, "HEAD"])?;
    let next_tag_exists = git_success(
        root,
        &[
            "show-ref",
            "--verify",
            "--quiet",
            &format!("refs/tags/v{}", status.next),
        ],
    )?;
    let mut feeds_match = false;
    if releases
        .iter()
        .any(|r| r["tag_name"] == tag && r["draft"] == false)
    {
        feeds_match = true;
        let required = required_assets(&read(root, ".github/workflows/release.yml")?)?;
        for channel in ["osx", "win", "linux"] {
            let feed_name = format!("releases.{channel}.json");
            if !required.iter().any(|asset| asset == &feed_name) {
                continue;
            }
            let feed = gh(
                root,
                &[
                    "release",
                    "download",
                    &tag,
                    "--repo",
                    REPO,
                    "--pattern",
                    &format!("releases.{channel}.json"),
                    "--output",
                    "-",
                ],
            )?;
            feeds_match &= feed_matches(&serde_json::from_str(&feed)?, status.published.version);
        }
    }
    Ok(Evidence {
        head,
        main,
        releases,
        ci,
        in_progress: InProgress {
            release_build: active_releases,
            release_pr,
        },
        tags: Tags {
            next_exists: next_tag_exists,
            published_is_ancestor: published_tag_is_ancestor,
        },
        feeds_match,
        hold: std::env::var_os("RELEASE_HOLD").is_some_and(|s| s == "true"),
        uncommitted: !working_tree_is_clean(root)?,
    })
}

pub(crate) fn watch(root: &Path, args: &[String]) -> anyhow::Result<()> {
    let output = match args {
        [] => None,
        [flag] if flag == "--github-output" => {
            Some(std::env::var_os("GITHUB_OUTPUT").context("GITHUB_OUTPUT is required")?)
        }
        _ => bail!("usage: cargo xtask release-watch [--github-output]"),
    };
    consistent(root)?;
    let status = Status::read(root)?;
    let required = required_assets(&read(root, ".github/workflows/release.yml")?)?;
    let evidence = collect(root, &status)?;
    let verdict = readiness(&status, &evidence, &required, Date::today()?);
    let reason = verdict
        .err()
        .unwrap_or("ready to prepare a release pull request");
    println!(
        "Release watch: {} — {reason}",
        if verdict.is_ok() { "READY" } else { "HOLD" }
    );
    if let Some(path) = output {
        use std::io::Write as _;
        let mut file = fs::OpenOptions::new()
            .append(true)
            .create(true)
            .open(path)?;
        writeln!(
            file,
            "ready={}\nnext={}\nlevel={}\nreason={reason}",
            verdict.is_ok(),
            status.next,
            status.level.name()
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn fixture() -> (Status, Evidence, Vec<String>, Date) {
        let version = Version::parse("0.9.0").unwrap();
        let date = Date::parse("2026-11-24").unwrap();
        let today = Date::parse("2026-12-09").unwrap();
        let status = Status::of(
            &Changelog {
                waiting: 2,
                releases: vec![Released { version, date }],
            },
            today,
            Some(History {
                commits: 2,
                features: 1,
                fixes: 1,
                breaking: 0,
            }),
        );
        let evidence = Evidence {
            head: "abc".into(),
            main: "abc".into(),
            releases: vec![
                json!({"tag_name":"v0.9.0", "draft":false, "prerelease":false, "published_at":"2026-11-24T14:00:00Z", "assets":[{"name":"sovra-macos","state":"uploaded","size":42}]}),
            ],
            ci: vec![json!({"head_sha":"abc","status":"completed","conclusion":"success"})],
            in_progress: InProgress {
                release_build: false,
                release_pr: false,
            },
            tags: Tags {
                next_exists: false,
                published_is_ancestor: true,
            },
            feeds_match: true,
            hold: false,
            uncommitted: false,
        };
        (status, evidence, vec!["sovra-macos".into()], today)
    }

    #[test]
    fn only_complete_published_green_changes_are_ready() {
        let (status, evidence, assets, today) = fixture();
        assert!(readiness(&status, &evidence, &assets, today).is_ok());
        assert!(!complete_assets(
            &evidence.releases[0],
            &["sovra.exe".into()],
            status.published.version
        ));
    }

    #[test]
    fn every_missing_gate_blocks_an_automatic_bump() {
        for missing in 0..14 {
            let (mut status, mut evidence, assets, today) = fixture();
            match missing {
                0 => evidence.main = "new-main".into(),
                1 => evidence.hold = true,
                2 => evidence.in_progress.release_build = true,
                3 => evidence.in_progress.release_pr = true,
                4 => evidence.tags.next_exists = true,
                5 => evidence.tags.published_is_ancestor = false,
                6 => evidence.feeds_match = false,
                7 => evidence.releases[0]["assets"][0]["size"] = json!(0),
                8 => evidence.releases[0]["draft"] = json!(true),
                9 => status.history = None,
                10 => status.waiting = 0,
                11 => {
                    status.history = Some(History {
                        commits: 3,
                        ..History::default()
                    });
                }
                12 => status.published.version = Version::parse("0.10.0").unwrap(),
                13 => evidence.uncommitted = true,
                _ => unreachable!(),
            }
            assert!(
                readiness(&status, &evidence, &assets, today).is_err(),
                "missing gate {missing}"
            );
        }
    }

    #[test]
    fn a_green_old_commit_or_older_attempt_never_counts() {
        let (status, mut evidence, assets, today) = fixture();
        evidence.ci[0]["head_sha"] = json!("old");
        assert!(readiness(&status, &evidence, &assets, today).is_err());
        evidence.ci.insert(
            0,
            json!({"head_sha":"abc","status":"in_progress","conclusion":null}),
        );
        assert!(readiness(&status, &evidence, &assets, today).is_err());
        evidence.ci[0]["status"] = json!("completed");
        evidence.ci[0]["conclusion"] = json!("failure");
        assert!(readiness(&status, &evidence, &assets, today).is_err());
    }

    #[test]
    fn publication_time_not_changelog_date_controls_cadence() {
        let (mut status, mut evidence, assets, today) = fixture();
        evidence.releases[0]["published_at"] = json!("2026-12-09T01:00:00Z");
        assert!(readiness(&status, &evidence, &assets, today).is_err());
        evidence.releases[0]["published_at"] = json!("2026-12-08T01:00:00Z");
        assert!(readiness(&status, &evidence, &assets, today).is_ok());
        status.history.as_mut().unwrap().fixes = 0;
        assert!(readiness(&status, &evidence, &assets, today).is_err());
        evidence.releases[0]["published_at"] = json!("2026-12-02T01:00:00Z");
        assert!(readiness(&status, &evidence, &assets, today).is_ok());
    }

    #[test]
    fn breaking_stable_releases_require_an_owner_decision() {
        let (mut status, mut evidence, assets, today) = fixture();
        status.published.version = Version::parse("1.2.0").unwrap();
        status.history.as_mut().unwrap().breaking = 1;
        evidence.releases[0]["tag_name"] = json!("v1.2.0");
        assert_eq!(
            readiness(&status, &evidence, &assets, today),
            Err("a breaking change needs the owner's major-version decision")
        );
    }

    #[test]
    fn feed_versions_and_full_packages_are_verified() {
        let version = Version::parse("0.9.0").unwrap();
        let mut feed = json!({"Assets":[{"Version":"0.9.0","Type":"Full","Size":42}]});
        assert!(feed_matches(&feed, version));
        feed["Assets"][0]["Version"] = json!("0.8.0");
        assert!(!feed_matches(&feed, version));
        assert!(!feed_matches(&json!({"Assets":[]}), version));
    }

    #[test]
    fn package_inventory_is_shared_with_packaging() {
        let root = crate::root().unwrap();
        let assets =
            required_assets(&read(&root, ".github/workflows/release.yml").unwrap()).unwrap();
        assert_eq!(assets.len(), 11);
        assert!(assets.contains(&"SovraHarness-@VERSION@-full.nupkg".into()));
        assert!(
            !assets
                .iter()
                .any(|asset| asset.contains("linux") || asset.contains("AppImage")),
            "linux is not a required asset until it can be signed"
        );
    }

    #[test]
    fn filtered_github_pages_are_all_checked() {
        assert_eq!(
            flatten_pages("[{\"id\":1}]\n[]\n[{\"id\":2}]").unwrap(),
            json!([{"id":1},{"id":2}])
        );
        assert!(flatten_pages("[{\"id\":1}]\ntruncated").is_err());
        assert!(flatten_pages("{\"message\":\"denied\"}").is_err());
    }
}

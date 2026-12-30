//! Reviewed branch updates for Code and paired devices. The only operation
//! allowed to use a transport is a confirmed pull of one configured upstream.

use super::{Output, QUICK, SLOW, git_with};
use sovra_core::code::{
    git_map::pull_upstream,
    integration::{Action, Branch, Phase, Report, Request},
    visible::visible_start,
};
use std::path::Path;

const STALE: &str = "The branch or its commits changed. Review the branches again.";
const READ: &str = "Git couldn’t read this project. Check its folder and refresh.";
const DIRTY: &str = "The project has local changes. Save or move them, then review again.";
const LIMIT: usize = 50;

/// Never pass Git's raw errors to the phone. In particular, fetch errors can
/// contain remote URLs with credentials. Disable external commands even for
/// status and merge-tree, which can otherwise run filters and merge drivers.
async fn invoke(dir: &Path, args: &[&str], protocol: &str) -> Result<Output, String> {
    let mut command = vec![
        "-c",
        "core.hooksPath=/dev/null",
        "-c",
        "core.fsmonitor=false",
        "-c",
        "credential.helper=",
        "-c",
        "credential.interactive=false",
        "-c",
        "submodule.recurse=false",
        "-c",
        "rerere.enabled=false",
        "-c",
        "filter.lfs.process=",
        "-c",
        "filter.lfs.smudge=",
        "-c",
        "filter.lfs.clean=",
        "-c",
        "filter.lfs.required=true",
    ];
    command.extend_from_slice(args);
    git_with(
        dir,
        &[
            ("GIT_NO_LAZY_FETCH", "1"),
            ("GIT_NO_REPLACE_OBJECTS", "1"),
            ("GIT_ALLOW_PROTOCOL", protocol),
            ("GIT_SSH_COMMAND", "ssh -o BatchMode=yes"),
            ("GIT_ASKPASS", ""),
            ("SSH_ASKPASS", ""),
        ],
        &command,
        if matches!(args[0], "merge" | "merge-tree" | "fetch") {
            SLOW
        } else {
            QUICK
        },
    )
    .await
}

async fn read(dir: &Path, args: &[&str]) -> Result<String, String> {
    let result = invoke(dir, args, "").await?;
    if !result.success {
        return Err(READ.into());
    }
    Ok(result.stdout)
}

fn clipped(text: &str, limit: usize) -> String {
    let (mut shown, rest) = visible_start(text, limit);
    if rest > 0 {
        shown.push('…');
    }
    shown
}

fn id(text: &str) -> Result<&str, String> {
    if matches!(text.len(), 40 | 64) && text.bytes().all(|c| c.is_ascii_hexdigit()) {
        Ok(text)
    } else {
        Err(STALE.into())
    }
}

#[derive(PartialEq, Eq)]
struct Checkout {
    target: String,
    head: String,
    upstream: String,
    remote: String,
    remote_ref: String,
}

async fn checkout(dir: &Path) -> Result<Checkout, String> {
    let head = invoke(dir, &["symbolic-ref", "--quiet", "HEAD"], "").await?;
    let target_ref = head.stdout.trim_end();
    let target = target_ref
        .strip_prefix("refs/heads/")
        .filter(|name| !name.is_empty() && name.len() <= 1024)
        .ok_or("Open a Git project with a branch checked out before updating.")?;
    let format = "--format=%(refname)%00%(objectname)%00%(upstream)%00%(upstream:remotename)%00%(upstream:remoteref)";
    let output = read(dir, &["for-each-ref", "--count=1", format, target_ref]).await?;
    let fields = output
        .trim_end_matches('\n')
        .split('\0')
        .collect::<Vec<_>>();
    let [name, hash, upstream, remote, remote_ref] = fields.as_slice() else {
        return Err("Save a first commit on this branch before updating.".into());
    };
    if *name != target_ref {
        return Err(STALE.into());
    }
    let tracking = pull_upstream(upstream, remote, remote_ref).unwrap_or_default();
    Ok(Checkout {
        target: target.into(),
        head: id(hash)?.into(),
        upstream: tracking.into(),
        remote: (*remote).into(),
        remote_ref: (*remote_ref).into(),
    })
}

async fn list(dir: &Path, report: &mut Report) -> Result<(), String> {
    // Paths can contain newlines. Only the separator before each ref is a newline.
    let output = read(
        dir,
        &[
            "for-each-ref",
            "--count=501",
            "--sort=-committerdate",
            "--format=%(refname:lstrip=2)%00%(objectname)%00%(worktreepath)%00%(subject)%00",
            "refs/heads/",
        ],
    )
    .await?;
    let mut fields = output.split('\0');
    while let (Some(name), Some(tip), Some(folder), Some(subject)) =
        (fields.next(), fields.next(), fields.next(), fields.next())
    {
        if report.branches.len() == 500 {
            report.finish(
                Phase::Ready,
                "Showing the 500 most recently updated local branches.",
            );
            return Ok(());
        }
        let name = name.trim_start_matches('\n');
        if name.len() > 1024 {
            return Err("A branch name is too long to review here.".into());
        }
        report.branches.push(Branch {
            name: name.to_owned(),
            tip: id(tip)?.into(),
            folder: clipped(folder, 2048),
            subject: clipped(subject, 240),
        });
    }
    report.finish(Phase::Ready, "Choose a branch to review its changes.");
    Ok(())
}

async fn ensure_clean(dir: &Path) -> Result<(), String> {
    let settings = read(dir, &["config", "--name-only", "-z", "--list"]).await?;
    if settings.split('\0').any(|key| {
        // Git normalizes the section and key but preserves the case-sensitive subsection.
        (key.starts_with("filter.")
            && !matches!(
                key,
                "filter.lfs.process"
                    | "filter.lfs.clean"
                    | "filter.lfs.smudge"
                    | "filter.lfs.required"
            ))
            || (key.starts_with("merge.") && key.ends_with(".driver"))
            || (key.starts_with("branch.") && key.ends_with(".mergeoptions"))
            || (key.starts_with("remote.")
                && matches!(key.rsplit('.').next(), Some("vcs" | "uploadpack")))
    }) {
        return Err(
            "This repository uses custom Git commands. Review and update it in Git.".into(),
        );
    }
    // A custom signing program is harmless for ordinary unsigned merges.
    // If Git must invoke it for verification, leave the update to the person.
    if settings
        .split('\0')
        .any(|key| key.starts_with("gpg.") && key.ends_with(".program"))
        && settings
            .split('\0')
            .any(|key| key == "merge.verifysignatures")
        && read(
            dir,
            &["config", "--bool", "--get", "merge.verifysignatures"],
        )
        .await?
        .trim()
            == "true"
    {
        return Err(
            "The project verifies signatures with a custom program. Update it in Git.".into(),
        );
    }
    let meta = read(dir, &["rev-parse", "--absolute-git-dir"]).await?;
    let meta = Path::new(meta.trim_end_matches('\n'));
    for marker in [
        "MERGE_HEAD",
        "CHERRY_PICK_HEAD",
        "REVERT_HEAD",
        "REBASE_HEAD",
        "rebase-merge",
        "rebase-apply",
        "sequencer",
        "BISECT_START",
        "index.lock",
    ] {
        match tokio::fs::symlink_metadata(meta.join(marker)).await {
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            _ => {
                return Err(
                    "Finish the Git operation already in progress, then review again.".into(),
                );
            }
        }
    }
    let changes = read(
        dir,
        &[
            "status",
            "--porcelain=v2",
            "--ignore-submodules=none",
            "--untracked-files=normal",
            "-z",
        ],
    )
    .await?;
    if !changes.is_empty() {
        return Err(DIRTY.into());
    }
    Ok(())
}

async fn ref_tip(dir: &Path, reference: &str) -> Result<String, String> {
    let hash = read(dir, &["show-ref", "--verify", "--hash", reference])
        .await
        .map_err(|_| STALE)?;
    Ok(id(hash.trim())?.to_owned())
}

async fn fetch(dir: &Path, current: &Checkout) -> Result<String, String> {
    let url = read(dir, &["remote", "get-url", &current.remote]).await?;
    let url = url.trim_end_matches('\n');
    let protocol = if url.starts_with("https://") {
        "https"
    } else if url.starts_with("ssh://")
        || (!url.contains("://")
            && url
                .split_once(':')
                .is_some_and(|(host, _)| host.contains('@') && !host.contains('/')))
    {
        "ssh"
    } else if Path::new(url).is_absolute() {
        "file"
    } else {
        return Err("Use an HTTPS, SSH or local folder remote to download updates.".into());
    };
    // Explicit destination and empty refmap prevent configured fetch rules
    // from updating other branches. Never use a mutable FETCH_HEAD for merge.
    let reference = format!("refs/remotes/{}", current.upstream);
    let mapping = format!("{}:{reference}", current.remote_ref);
    let result = invoke(
        dir,
        &[
            "fetch",
            "--no-tags",
            "--no-prune",
            "--no-recurse-submodules",
            "--no-auto-maintenance",
            "--no-write-fetch-head",
            "--refmap=",
            "--",
            &current.remote,
            &mapping,
        ],
        protocol,
    )
    .await?;
    if !result.success {
        return Err(
            "Couldn’t download this branch. Check the remote and sign-in, then try again.".into(),
        );
    }
    ref_tip(dir, &reference).await
}

async fn preview(
    dir: &Path,
    report: &mut Report,
    pull: bool,
) -> Result<(usize, Vec<String>), String> {
    let range = format!("{}..{}", report.head, report.tip);
    report.commits = read(dir, &["rev-list", "--count", &range])
        .await?
        .trim()
        .parse()
        .map_err(|_| READ)?;
    if report.commits == 0 {
        report.finish(Phase::Done, "The project already contains these commits.");
        return Ok((0, Vec::new()));
    }
    let tree = if pull {
        if !invoke(
            dir,
            &["merge-base", "--is-ancestor", &report.head, &report.tip],
            "",
        )
        .await?
        .success
        {
            return Err(
                "Local and remote work have diverged. Review the branches in Git before updating."
                    .into(),
            );
        }
        report.tip.clone()
    } else {
        let merge = invoke(
            dir,
            &[
                "merge-tree",
                "--write-tree",
                "--name-only",
                "-z",
                &report.head,
                &report.tip,
            ],
            "",
        )
        .await?;
        let mut parts = merge.stdout.split('\0');
        let tree = parts.next().unwrap_or_default();
        if !merge.success {
            let mut paths = parts.take_while(|p| !p.is_empty());
            report.files = paths
                .by_ref()
                .take(LIMIT)
                .map(|p| clipped(p, 1024))
                .collect();
            let total = report.files.len() + paths.count();
            return Err(if total == 0 {
                "Git couldn’t combine these histories. Review the branches in Git.".into()
            } else if total > LIMIT {
                format!(
                    "The branches conflict. Showing the first {LIMIT} of {total} conflicting files. Resolve them in Git and review again."
                )
            } else {
                "The branches conflict. Resolve the listed files in Git and review again.".into()
            });
        }
        id(tree)?.to_owned()
    };
    let changed = read(
        dir,
        &[
            "diff",
            "--no-ext-diff",
            "--no-textconv",
            "--no-relative",
            "--name-status",
            "--no-renames",
            "-z",
            &report.head,
            &tree,
            "--",
        ],
    )
    .await?;
    let mut added = Vec::new();
    let mut fields = changed.split('\0');
    let mut total = 0;
    while let (Some(status), Some(path)) = (fields.next(), fields.next()) {
        total += 1;
        if total <= LIMIT {
            report.files.push(clipped(path, 1024));
        }
        if status == "A" {
            added.push(path.to_owned());
        }
    }
    Ok((total, added))
}

// Even --no-overwrite-ignore can replace a private file in a non-fast-forward
// merge. Check every addition, including ones beyond the phone's display cap.
// Never follow an ignored symlink into a different folder.
async fn check_additions(dir: &Path, added: &[String]) -> Result<(), String> {
    if added.is_empty() {
        return Ok(());
    }
    let root = read(dir, &["rev-parse", "--show-toplevel"]).await?;
    let root = Path::new(root.trim_end_matches('\n'));
    for path in added {
        if path.contains('\u{fffd}')
            || !Path::new(path)
                .components()
                .all(|p| matches!(p, std::path::Component::Normal(_)))
        {
            return Err("Git couldn’t verify a new file name. Review it in Git.".into());
        }
        let mut full = root.to_path_buf();
        let mut pieces = Path::new(path).components().peekable();
        while let Some(part) = pieces.next() {
            full.push(part);
            match tokio::fs::symlink_metadata(&full).await {
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => break,
                Ok(meta) if pieces.peek().is_some() && meta.is_dir() => {}
                _ => {
                    return Err(format!(
                        "A file or folder already exists at {}. Move it to safety and review again.",
                        clipped(path, 240)
                    ));
                }
            }
        }
    }
    Ok(())
}

fn result_message(text: &str, total: usize) -> String {
    if total > LIMIT {
        format!("{text} Showing the first {LIMIT} of {total} changed files.")
    } else {
        text.to_owned()
    }
}

pub(in crate::code) async fn run(
    project: &Path,
    request: &Request,
    report: &mut Report,
    progress: impl Fn(&Report) + Send + Sync,
) -> Result<(), String> {
    if !request.valid() || project != Path::new(&request.project) {
        return Err(STALE.into());
    }
    let current = checkout(project).await?;
    let pull = request.action == Action::Pull;
    if matches!(request.action, Action::Merge | Action::Pull)
        && (current.head != request.head
            || current.target != request.target
            || (pull && (current.upstream.is_empty() || current.upstream != request.upstream)))
    {
        return Err(STALE.into());
    }
    report.head.clone_from(&current.head);
    report.target.clone_from(&current.target);
    report.upstream.clone_from(&current.upstream);
    if request.action == Action::List {
        return list(project, report).await;
    }
    report.step("Checking for unsaved work and unfinished Git operations…");
    progress(report);
    ensure_clean(project).await?;
    let reference = if pull {
        format!("refs/remotes/{}", current.upstream)
    } else {
        format!("refs/heads/{}", request.source)
    };
    report.tip = if pull {
        report.step(format!("Downloading updates from {}…", report.upstream));
        progress(report);
        if current != checkout(project).await? {
            return Err(STALE.into());
        }
        fetch(project, &current).await?
    } else {
        let tip = ref_tip(project, &reference).await?;
        if request.action == Action::Merge && tip != request.tip {
            return Err(STALE.into());
        }
        tip
    };
    report.step("Checking commits and files for conflicts…");
    progress(report);
    let (total, added) = tokio::time::timeout(SLOW, preview(project, report, pull))
        .await
        .map_err(|_| "The file review took too long. Try reviewing this branch in Git.")??;
    if report.commits == 0 {
        return Ok(());
    }
    if request.action != Action::Preview {
        report.step(if pull {
            "Checking that the project can fast-forward safely…"
        } else {
            "Checking the two branches one last time…"
        });
        progress(report);
        ensure_clean(project).await?;
    }
    // Only fetch local titles for a preview. Use the same immutable revisions
    // as the file comparison and recheck the refs before accepting a review.
    let range =
        (request.action == Action::Preview).then(|| format!("{}..{}", report.head, report.tip));
    let (checked, log) = tokio::join!(
        tokio::time::timeout(QUICK, check_additions(project, &added)),
        super::recent_history(project, range.as_deref(), 5),
    );
    checked.map_err(|_| "Checking new files took too long. Review this branch in Git.")??;
    if ref_tip(project, &reference).await? != report.tip || current != checkout(project).await? {
        return Err(STALE.into());
    }
    if request.action == Action::Preview {
        report.commit_preview = log
            .and_then(|log| sovra_core::code::git_map::history(&log, &report.tip))
            .unwrap_or_default();
        report.finish(
            Phase::Ready,
            result_message("Review the commits and files before merging.", total),
        );
        return Ok(());
    }
    let message = format!("Merge {} into {}", request.source, request.target);
    let mut args = vec![
        "merge",
        "--strategy=ort",
        "--no-edit",
        "--no-autostash",
        "--no-overwrite-ignore",
        "--no-stat",
        "--no-gpg-sign",
    ];
    if pull {
        args.push("--ff-only");
    } else {
        args.extend(["--ff", "-m", &message]);
    }
    args.push(&report.tip);
    if !invoke(project, &args, "").await?.success {
        return Err(
            "Git stopped the update. Check the project’s files and Git status before trying again."
                .into(),
        );
    }
    report.finish(
        Phase::Done,
        result_message(
            if pull {
                "The project is up to date."
            } else {
                "Merged into the project. The source branch is still available."
            },
            total,
        ),
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::code::git::tests::repository;
    use std::fs;

    fn git(dir: &Path, args: &[&str]) -> String {
        let result = std::process::Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&result.stderr)
        );
        String::from_utf8(result.stdout).unwrap().trim().to_owned()
    }

    fn save(dir: &Path, path: &str, text: &str) {
        fs::write(dir.join(path), text).unwrap();
        git(dir, &["add", "--", path]);
        git(dir, &["commit", "-qm", text]);
    }

    fn request(dir: &Path, source: Option<&str>) -> Request {
        Request::read(dir.to_str().unwrap(), "review".into(), source)
    }

    async fn checked(dir: &Path, req: &Request) -> Result<Report, String> {
        let mut report = Report::start(req);
        run(dir, req, &mut report, |step| {
            assert_ne!(step.message, "");
        })
        .await?;
        Ok(report)
    }

    #[tokio::test]
    async fn merge_review_only_lists_recent_incoming_commits() {
        let repo = repository();
        let dir = repo.path();
        git(dir, &["switch", "-qc", "weekly"]);
        for n in 1..=7 {
            save(dir, "plan", &format!("Week {n}"));
        }
        git(dir, &["switch", "-q", "main"]);
        save(dir, "notes", "Keep destination notes");
        let plan = checked(dir, &request(dir, Some("weekly"))).await.unwrap();
        assert_eq!(plan.commits, 7);
        assert_eq!(
            plan.commit_preview
                .iter()
                .map(|c| c.subject.as_str())
                .collect::<Vec<_>>(),
            ["Week 7", "Week 6", "Week 5", "Week 4", "Week 3"]
        );
    }

    #[tokio::test]
    async fn reviewed_merge_keeps_branch_and_omits_instructions_and_hooks() {
        let repo = repository();
        let dir = repo.path();
        git(dir, &["switch", "-qc", "topic"]);
        save(dir, "new page", "from topic");
        git(dir, &["switch", "-q", "main"]);
        save(dir, "other", "from main");
        let list = checked(dir, &request(dir, None)).await.unwrap();
        assert_eq!(list.target, "main");
        assert_eq!(list.branches.len(), 2);
        let branch = list.branches.iter().find(|b| b.name == "topic").unwrap();
        assert_eq!(branch.subject, "from topic");
        assert_eq!(branch.folder, "");
        let preview = request(dir, Some("topic"));
        let plan = checked(dir, &preview).await.unwrap();
        assert_eq!(plan.phase, Phase::Ready);
        assert_eq!(plan.head, list.head);
        assert_eq!(plan.tip, branch.tip);
        assert_eq!(plan.commits, 1);
        assert_eq!(plan.commit_preview.len(), 1);
        assert_eq!(plan.commit_preview[0].id, plan.tip);
        assert_eq!(plan.commit_preview[0].subject, "from topic");
        assert!(
            serde_json::to_value(&plan)
                .unwrap()
                .get("commit_preview")
                .is_none()
        );
        assert_eq!(plan.files, ["new page"]);
        assert!(!dir.join("new page").exists());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let hook = dir.join(".git/no-hooks/post-merge");
            fs::create_dir_all(hook.parent().unwrap()).unwrap();
            fs::write(&hook, "#!/bin/sh\ntouch hook-ran\n").unwrap();
            fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
        }
        let apply = plan.confirmed("confirmed".into(), "private checklist".into());
        let result = checked(dir, &apply).await.unwrap();
        assert_eq!(result.phase, Phase::Done);
        assert_eq!(
            fs::read_to_string(dir.join("new page")).unwrap(),
            "from topic"
        );
        assert!(!dir.join("hook-ran").exists());
        assert!(!git(dir, &["log", "-1", "--format=%B"]).contains("private checklist"));
        assert_eq!(git(dir, &["rev-parse", "HEAD^2"]), plan.tip);
        assert_eq!(git(dir, &["rev-parse", "topic"]), plan.tip);
        assert_eq!(checked(dir, &preview).await.unwrap().phase, Phase::Done);
    }

    #[tokio::test]
    async fn a_large_preview_keeps_the_total_in_its_final_message() {
        let repo = repository();
        let dir = repo.path();
        git(dir, &["switch", "-qc", "topic"]);
        for index in 0..=LIMIT {
            fs::write(dir.join(format!("file-{index}")), "change").unwrap();
        }
        git(dir, &["add", "-A"]);
        git(dir, &["commit", "-qm", "many files"]);
        git(dir, &["switch", "-q", "main"]);
        let plan = checked(dir, &request(dir, Some("topic"))).await.unwrap();
        assert_eq!(plan.files.len(), LIMIT);
        assert!(plan.message.contains("50 of 51"));
    }

    #[tokio::test]
    async fn stale_source_target_or_dirty_project_block_a_write() {
        let repo = repository();
        let dir = repo.path();
        git(dir, &["switch", "-qc", "topic"]);
        save(dir, "page", "from topic");
        git(dir, &["switch", "-q", "main"]);
        let preview = checked(dir, &request(dir, Some("topic"))).await.unwrap();
        let apply = preview.confirmed("apply".into(), String::new());
        git(dir, &["switch", "-qc", "other"]);
        assert_eq!(checked(dir, &apply).await.unwrap_err(), STALE);
        git(dir, &["switch", "-q", "main"]);
        fs::write(dir.join("page"), "local").unwrap();
        assert_eq!(checked(dir, &apply).await.unwrap_err(), DIRTY);
        assert_eq!(fs::read_to_string(dir.join("page")).unwrap(), "local");
        fs::rename(dir.join("page"), dir.join(".git/kept")).unwrap();
        git(dir, &["switch", "-q", "topic"]);
        save(dir, "page", "newer");
        git(dir, &["switch", "-q", "main"]);
        assert_eq!(checked(dir, &apply).await.unwrap_err(), STALE);
        assert_eq!(git(dir, &["rev-parse", "HEAD"]), preview.head);
        assert!(!dir.join("page").exists());
    }

    #[tokio::test]
    async fn conflict_preview_and_ignored_collision_leave_local_work_intact() {
        let repo = repository();
        let dir = repo.path();
        git(dir, &["branch", "clash"]);
        git(dir, &["switch", "-qc", "topic"]);
        save(dir, "secret", "from topic");
        git(dir, &["switch", "-q", "clash"]);
        save(dir, "README.md", "competing change");
        git(dir, &["switch", "-q", "main"]);
        save(dir, "README.md", "local change");
        let req = request(dir, Some("clash"));
        let mut report = Report::start(&req);
        assert!(run(dir, &req, &mut report, |_| {}).await.is_err());
        assert_eq!(report.files, ["README.md"]);
        assert!(!dir.join(".git/MERGE_HEAD").exists());
        let preview = checked(dir, &request(dir, Some("topic"))).await.unwrap();
        fs::write(dir.join(".git/info/exclude"), "secret\n").unwrap();
        fs::write(dir.join("secret"), "private").unwrap();
        let apply = preview.confirmed("merge".into(), String::new());
        assert!(
            checked(dir, &apply)
                .await
                .unwrap_err()
                .contains("already exists")
        );
        assert_eq!(fs::read_to_string(dir.join("secret")).unwrap(), "private");
        assert_eq!(git(dir, &["rev-parse", "HEAD"]), preview.head);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn ignored_symlink_added_during_progress_never_redirects_a_write() {
        let repo = repository();
        let dir = repo.path();
        git(dir, &["switch", "-qc", "topic"]);
        fs::create_dir(dir.join("new")).unwrap();
        save(dir, "new/page", "from topic");
        git(dir, &["switch", "-q", "main"]);
        fs::write(dir.join(".git/info/exclude"), "new\n").unwrap();
        let outside = tempfile::tempdir().unwrap();
        let preview = checked(dir, &request(dir, Some("topic"))).await.unwrap();
        let req = preview.confirmed("apply".into(), String::new());
        let mut report = Report::start(&req);
        let result = run(dir, &req, &mut report, |step| {
            if step.commits > 0 {
                std::os::unix::fs::symlink(outside.path(), dir.join("new")).unwrap();
            }
        })
        .await;
        assert!(result.unwrap_err().contains("already exists"));
        assert!(!outside.path().join("page").exists());
        assert_eq!(git(dir, &["rev-parse", "HEAD"]), preview.head);
    }

    #[tokio::test]
    async fn explicit_pull_only_downloads_tracking_branch_and_refuses_divergence() {
        let repo = repository();
        let dir = repo.path();
        let temp = tempfile::tempdir().unwrap();
        let remote = temp.path().join("remote");
        let path = remote.to_str().unwrap();
        git(dir, &["clone", "--quiet", dir.to_str().unwrap(), path]);
        git(&remote, &["config", "user.email", "test@sovra.invalid"]);
        git(&remote, &["config", "user.name", "Sovra Test"]);
        git(&remote, &["config", "commit.gpgsign", "false"]);
        git(&remote, &["config", "core.hooksPath", ".git/no-hooks"]);
        git(dir, &["remote", "add", "origin", path]);
        git(dir, &["config", "branch.main.remote", "origin"]);
        git(dir, &["config", "branch.main.merge", "refs/heads/main"]);
        save(&remote, "updates", "first update");
        git(&remote, &["branch", "elsewhere"]);
        let list = checked(dir, &request(dir, None)).await.unwrap();
        assert_eq!(list.upstream, "origin/main");
        assert_eq!(git(dir, &["branch", "-r"]), "");
        let pull = list.confirmed("pull".into(), String::new());
        assert!(pull.reviewed(Some(&list)));
        git(
            dir,
            &["config", "branch.main.merge", "refs/heads/elsewhere"],
        );
        assert_eq!(checked(dir, &pull).await.unwrap_err(), STALE);
        assert_eq!(git(dir, &["branch", "-r"]), "");
        git(dir, &["config", "branch.main.merge", "refs/heads/main"]);
        let done = checked(dir, &pull).await.unwrap();
        assert_eq!(done.phase, Phase::Done);
        assert_eq!(done.files, ["updates"]);
        // Git may also create a symbolic origin/HEAD when fetching main.
        let branches = git(dir, &["branch", "-r"]);
        assert!(matches!(
            branches.as_str(),
            "origin/main" | "origin/HEAD -> origin/main\n  origin/main"
        ));
        assert_eq!(
            git(dir, &["rev-parse", "HEAD"]),
            git(&remote, &["rev-parse", "HEAD"])
        );
        save(dir, "work", "local work");
        save(&remote, "updates", "second update");
        let latest = checked(dir, &request(dir, None)).await.unwrap();
        let apply = latest.confirmed("update".into(), String::new());
        assert!(checked(dir, &apply).await.unwrap_err().contains("diverged"));
        assert_eq!(git(dir, &["rev-parse", "HEAD"]), latest.head);
        assert_eq!(
            fs::read_to_string(dir.join("updates")).unwrap(),
            "first update"
        );
    }
}

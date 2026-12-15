//! Whole-folder snapshots in a shadow git repository, as `OpenCode` keeps them: a bare
//! repository under the Code data directory whose work tree is the project folder.
//! The project's own `.git`, index and ignore rules are untouched (the shadow only
//! reads `.gitignore`), and it works in folders that aren't repositories at all.
//! Restore plans are bounded by recorded before/after pairs. Later unrelated files
//! stay untouched, and changes to an owned path cause a conflict before mutation.

use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, PoisonError, Weak};
use std::time::Duration;

use sha2::{Digest as _, Sha256};

use super::git::{git_env, git_env_records};

/// Snapshots scan the whole folder; a big one takes a while the first time.
const SNAPSHOT_TIMEOUT: Duration = Duration::from_secs(120);
/// Files restored per `git checkout` call, to keep the command line short.
const RESTORE_BATCH: usize = 200;
/// A file the shadow doesn't track yet is left out of snapshots above this size, as
/// `OpenCode` leaves it out: build outputs and downloads that aren't ignored would
/// otherwise fill the store and slow every request.
const MAX_UNTRACKED_FILE_BYTES: u64 = 2 * 1024 * 1024;
/// Untracked paths whose sizes are looked up in one go.
const STAT_BATCH: usize = 2048;

/// The shadow repository for one project folder.
#[derive(Debug, Clone)]
pub(super) struct Shadow {
    git_dir: PathBuf,
    work_tree: PathBuf,
    operation: Arc<tokio::sync::Mutex<()>>,
}

type OperationLocks = Mutex<HashMap<PathBuf, Weak<tokio::sync::Mutex<()>>>>;
static OPERATIONS: LazyLock<OperationLocks> = LazyLock::new(Mutex::default);

#[derive(Clone)]
struct RestorePath {
    tree: String,
    before: Option<String>,
    expected: Option<String>,
}

fn operation_lock(path: &Path) -> Arc<tokio::sync::Mutex<()>> {
    let mut locks = OPERATIONS.lock().unwrap_or_else(PoisonError::into_inner);
    locks.retain(|_, lock| lock.strong_count() > 0);
    if let Some(lock) = locks.get(path).and_then(Weak::upgrade) {
        return lock;
    }
    let lock = Arc::new(tokio::sync::Mutex::new(()));
    locks.insert(path.to_path_buf(), Arc::downgrade(&lock));
    lock
}

/// Lets a test hold one folder's snapshots, standing in for a folder so big
/// that git takes minutes over it.
#[cfg(test)]
pub(super) mod hold {
    use std::collections::HashMap;
    use std::path::{Path, PathBuf};
    use std::sync::{Arc, LazyLock, Mutex, PoisonError};

    type Gate = Arc<tokio::sync::Semaphore>;
    static HELD: LazyLock<Mutex<HashMap<PathBuf, Gate>>> = LazyLock::new(Mutex::default);

    /// Snapshots of `folder` wait until [`release`] is called for it.
    pub(in super::super) fn hold(folder: &Path) {
        HELD.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(folder.to_owned(), Arc::new(tokio::sync::Semaphore::new(0)));
    }

    pub(in super::super) fn release(folder: &Path) {
        if let Some(gate) = HELD
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(folder)
        {
            gate.close();
        }
    }

    pub(super) async fn wait(folder: &Path) {
        let gate = HELD
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(folder)
            .cloned();
        if let Some(gate) = gate {
            // Closing the gate is the release; no permit is ever handed out.
            let _ = gate.acquire().await;
        }
    }
}

impl Shadow {
    /// `data` is the Code data directory; the shadow lives under `snapshot/<hash>`.
    pub(super) fn new(data: &Path, project: &Path) -> Self {
        let mut hasher = Sha256::new();
        hasher.update(project.to_string_lossy().as_bytes());
        let mut hash = String::with_capacity(64);
        for byte in hasher.finalize() {
            let _ = write!(hash, "{byte:02x}");
        }
        let git_dir = data.join("snapshot").join(&hash[..16]);
        let operation = operation_lock(&git_dir);
        Self {
            git_dir,
            operation,
            work_tree: project.to_path_buf(),
        }
    }

    fn env(&self) -> Vec<(String, String)> {
        vec![
            (
                "GIT_DIR".into(),
                self.git_dir.to_string_lossy().into_owned(),
            ),
            (
                "GIT_WORK_TREE".into(),
                self.work_tree.to_string_lossy().into_owned(),
            ),
            (
                "GIT_INDEX_FILE".into(),
                self.git_dir.join("index").to_string_lossy().into_owned(),
            ),
        ]
    }

    async fn run(&self, args: &[&str]) -> Result<String, String> {
        let env = self.env();
        let env: Vec<(&str, &str)> = env.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        let (ok, stdout, stderr) = git_env(&self.work_tree, &env, args, SNAPSHOT_TIMEOUT).await?;
        if ok {
            Ok(stdout)
        } else {
            Err(stderr.trim().chars().take(400).collect())
        }
    }

    async fn ensure(&self) -> Result<(), String> {
        if tokio::fs::try_exists(self.git_dir.join("HEAD"))
            .await
            .unwrap_or(false)
        {
            return Ok(());
        }
        tokio::fs::create_dir_all(&self.git_dir)
            .await
            .map_err(|error| format!("Could not create the snapshot store: {error}"))?;
        let target = self.git_dir.to_string_lossy().into_owned();
        // Plain `git init` (not through the work tree) so the project is never touched.
        let (ok, _, stderr) = git_env(
            &self.git_dir,
            &[],
            &["init", "--quiet", "--bare", "--", &target],
            SNAPSHOT_TIMEOUT,
        )
        .await?;
        if !ok {
            return Err(stderr.trim().to_owned());
        }
        // Never snapshot Sovra's own folder or the project's git internals.
        let exclude = self.git_dir.join("info");
        tokio::fs::create_dir_all(&exclude)
            .await
            .map_err(|error| error.to_string())?;
        tokio::fs::write(exclude.join("exclude"), ".git\n.sovra\n")
            .await
            .map_err(|error| error.to_string())
    }

    /// Records the folder as it is now and returns the tree id. Files the shadow
    /// doesn't track yet and larger than [`MAX_UNTRACKED_FILE_BYTES`] are left out.
    pub(super) async fn snapshot(&self) -> Result<String, String> {
        #[cfg(test)]
        hold::wait(&self.work_tree).await;
        let _operation = self.operation.lock().await;
        self.snapshot_locked().await
    }

    async fn snapshot_locked(&self) -> Result<String, String> {
        self.ensure().await?;
        let large = self.large_untracked().await?;
        if large.is_empty() {
            self.run(&["add", "--all", "--", "."]).await?;
        } else {
            // Any number of exclusions fits in a pathspec file, unlike a command line.
            let mut spec = String::from(".\0");
            for path in &large {
                let _ = write!(spec, ":(exclude){path}\0");
            }
            let spec_file = self.git_dir.join("pathspec");
            tokio::fs::write(&spec_file, spec)
                .await
                .map_err(|error| format!("Could not write the snapshot pathspec: {error}"))?;
            let spec_path = spec_file.to_string_lossy().into_owned();
            self.run(&[
                "add",
                "--all",
                "--pathspec-file-nul",
                "--pathspec-from-file",
                &spec_path,
            ])
            .await?;
        }
        Ok(self.run(&["write-tree"]).await?.trim().to_owned())
    }

    /// Untracked, not-ignored files over the size bound, as `/`-separated paths.
    ///
    /// The first snapshot of a folder lists every file in it, so the list is read
    /// as it comes and never held whole: a folder with a great many files must
    /// still get its snapshot.
    async fn large_untracked(&self) -> Result<Vec<String>, String> {
        let env = self.env();
        let env: Vec<(&str, &str)> = env.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        let (batches, mut listed) = tokio::sync::mpsc::channel(2);
        let listing = git_env_records(
            &self.work_tree,
            &env,
            &["ls-files", "--others", "--exclude-standard", "-z"],
            SNAPSHOT_TIMEOUT,
            STAT_BATCH,
            batches,
        );
        let sizing = async {
            let mut large = Vec::new();
            while let Some(paths) = listed.recv().await {
                large.extend(self.over_the_bound(paths).await);
            }
            large
        };
        let (listing, large) = tokio::join!(listing, sizing);
        let (ok, stderr) = listing?;
        if !ok {
            return Err(stderr.trim().chars().take(400).collect());
        }
        Ok(large)
    }

    /// Those of `paths` that are files larger than [`MAX_UNTRACKED_FILE_BYTES`].
    async fn over_the_bound(&self, paths: Vec<String>) -> Vec<String> {
        let work_tree = self.work_tree.clone();
        tokio::task::spawn_blocking(move || {
            paths
                .into_iter()
                .filter(|path| {
                    std::fs::symlink_metadata(work_tree.join(path))
                        .is_ok_and(|meta| meta.is_file() && meta.len() > MAX_UNTRACKED_FILE_BYTES)
                })
                .collect()
        })
        .await
        .unwrap_or_default()
    }

    /// Restores only paths changed in the recorded spans, oldest first. A path
    /// edited between spans or after the final recorded write is a conflict.
    pub(super) async fn restore_spans(
        &self,
        spans: &[(String, String)],
    ) -> Result<Vec<String>, String> {
        let _operation = self.operation.lock().await;
        let mut plan: BTreeMap<String, RestorePath> = BTreeMap::new();
        for (before, after) in spans {
            for (path, change) in self.changes(before, after).await? {
                match plan.get_mut(&path) {
                    Some(prior) => {
                        if prior.expected != change.before {
                            return Err(format!(
                                "Cannot revert {path}: it changed between the recorded requests. Your files were preserved."
                            ));
                        }
                        prior.expected = change.expected;
                    }
                    None => {
                        plan.insert(path, change);
                    }
                }
            }
        }
        if plan.is_empty() {
            return Ok(Vec::new());
        }
        let now = self.snapshot_locked().await?;
        // Compare against each span's completed state, not against the original
        // whole project. Later unrelated edits never enter the restoration plan.
        for (_, after) in spans.iter().rev() {
            let changed = self.changes(after, &now).await?;
            for (path, current) in changed {
                if let Some(restore) = plan.get(&path)
                    && restore.expected != current.expected
                {
                    return Err(format!(
                        "Cannot revert {path}: it changed after the helper's recorded work. Your files were preserved."
                    ));
                }
            }
        }
        // Validate every path before the first write. Git treats names literally;
        // a filename containing '*' or ':(' is never a pathspec.
        if let Err(error) = self.apply(&plan).await {
            let rollback = plan
                .iter()
                .map(|(path, change)| {
                    (
                        path.clone(),
                        RestorePath {
                            tree: now.clone(),
                            before: change.expected.clone(),
                            expected: change.before.clone(),
                        },
                    )
                })
                .collect();
            return Err(match self.apply(&rollback).await {
                Ok(()) => format!("Revert failed; the previous files were restored. {error}"),
                Err(rollback) => format!(
                    "Revert failed: {error} Restoring the previous files also failed: {rollback}. The recovery snapshot is {now}."
                ),
            });
        }
        Ok(plan.into_keys().collect())
    }

    pub(super) async fn changed_paths(
        &self,
        before: &str,
        after: &str,
    ) -> Result<Vec<String>, String> {
        // Results read file contents. A removed path, submodule or symbolic link
        // in an engine's output must never become a result read.
        Ok(self
            .changes(before, after)
            .await?
            .into_iter()
            .filter_map(|(path, change)| {
                let mode = change.expected.as_deref()?.split_once(' ')?.0;
                matches!(mode, "100644" | "100755").then_some(path)
            })
            .collect())
    }

    async fn changes(
        &self,
        before: &str,
        after: &str,
    ) -> Result<BTreeMap<String, RestorePath>, String> {
        for tree in [before, after] {
            if !matches!(tree.len(), 40 | 64) || !tree.bytes().all(|byte| byte.is_ascii_hexdigit())
            {
                return Err("Invalid snapshot reference.".into());
            }
        }
        let diff = self
            .run(&[
                "diff-tree",
                "-r",
                "--raw",
                "--no-abbrev",
                "--no-renames",
                "-z",
                before,
                after,
            ])
            .await?;
        let mut fields = diff.split_terminator('\0');
        let mut changes = BTreeMap::new();
        while let Some(record) = fields.next() {
            let path = fields.next().ok_or("Incomplete snapshot change list.")?;
            if path.contains('\u{fffd}')
                || !matches!(sovra_core::code::resolve(&self.work_tree.to_string_lossy(), path), sovra_core::code::ProjectPath::Inside(ref inside) if inside == path)
            {
                return Err(
                    "A snapshot contains an unsupported path; no files were restored.".into(),
                );
            }
            let columns: Vec<_> = record.trim_start_matches(':').split_whitespace().collect();
            if columns.len() != 5 {
                return Err("Invalid snapshot change list.".into());
            }
            let revision =
                |mode: &str, hash: &str| (mode != "000000").then(|| format!("{mode} {hash}"));
            changes.insert(
                path.to_owned(),
                RestorePath {
                    tree: before.to_owned(),
                    before: revision(columns[0], columns[2]),
                    expected: revision(columns[1], columns[3]),
                },
            );
        }
        Ok(changes)
    }

    async fn apply(&self, plan: &BTreeMap<String, RestorePath>) -> Result<(), String> {
        let mut checkout: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for (path, change) in plan {
            if change.before.is_some() {
                checkout.entry(&change.tree).or_default().push(path);
            }
        }
        // Remove newly introduced paths first, including a file replaced by a
        // directory. Git handles the opposite directory-to-file transition.
        for (path, change) in plan {
            if change.before.is_none() {
                match tokio::fs::remove_file(self.work_tree.join(path)).await {
                    Ok(()) => {}
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                    Err(error) => return Err(format!("Could not remove {path}: {error}")),
                }
            }
        }
        for (tree, paths) in checkout {
            for batch in paths.chunks(RESTORE_BATCH) {
                let mut args = vec!["--literal-pathspecs", "checkout", tree, "--"];
                args.extend(batch.iter().copied());
                self.run(&args).await?;
            }
        }
        Ok(())
    }

    #[cfg(test)]
    async fn restore_between(&self, before: &str, after: &str) -> Result<Vec<String>, String> {
        self.restore_spans(&[(before.to_owned(), after.to_owned())])
            .await
    }

    // Retained only for the original snapshot round-trip fixtures.
    #[cfg(test)]
    async fn restore(&self, tree: &str) -> Result<Vec<String>, String> {
        self.restore_between(tree, &self.snapshot().await?).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn snapshots_and_restores_a_plain_folder_without_touching_it() {
        let temp = tempfile::tempdir().unwrap();
        let project = temp.path().join("project");
        std::fs::create_dir_all(project.join("src")).unwrap();
        std::fs::write(project.join("src/lib.rs"), "one\n").unwrap();
        std::fs::write(project.join("keep.txt"), "keep\n").unwrap();
        std::fs::write(project.join(".gitignore"), "ignored.log\n").unwrap();
        std::fs::write(project.join("ignored.log"), "noise\n").unwrap();
        let shadow = Shadow::new(&temp.path().join("code"), &project);

        let before = shadow.snapshot().await.unwrap();
        assert_eq!(before.len(), 40);
        assert!(
            !project.join(".git").exists(),
            "the project gains no repository"
        );

        std::fs::write(project.join("src/lib.rs"), "two\n").unwrap();
        std::fs::write(project.join("src/new.rs"), "new\n").unwrap();
        std::fs::remove_file(project.join("keep.txt")).unwrap();
        std::fs::write(project.join("ignored.log"), "changed noise\n").unwrap();
        let after = shadow.snapshot().await.unwrap();
        assert_ne!(before, after);

        let restored = shadow.restore(&before).await.unwrap();
        assert_eq!(restored, ["keep.txt", "src/lib.rs", "src/new.rs"]);
        assert_eq!(
            std::fs::read_to_string(project.join("src/lib.rs")).unwrap(),
            "one\n"
        );
        assert_eq!(
            std::fs::read_to_string(project.join("keep.txt")).unwrap(),
            "keep\n"
        );
        assert!(!project.join("src/new.rs").exists());
        assert_eq!(
            std::fs::read_to_string(project.join("ignored.log")).unwrap(),
            "changed noise\n",
            "ignored files are neither saved nor restored"
        );
        assert_eq!(shadow.restore(&before).await.unwrap(), [] as [String; 0]);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn result_paths_exclude_removed_files_and_links() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("project");
        std::fs::create_dir(&root).unwrap();
        std::fs::write(root.join("removed.html"), "before").unwrap();
        let shadow = Shadow::new(&temp.path().join("code"), &root);
        let before = shadow.snapshot().await.unwrap();
        std::fs::remove_file(root.join("removed.html")).unwrap();
        std::fs::write(root.join("index.html"), "new page").unwrap();
        std::os::unix::fs::symlink("index.html", root.join("alias.html")).unwrap();
        let after = shadow.snapshot().await.unwrap();
        assert_eq!(
            shadow.changed_paths(&before, &after).await.unwrap(),
            ["index.html"]
        );
    }

    #[tokio::test]
    async fn restore_keeps_unrelated_edits_and_refuses_changed_owned_files() {
        let temp = tempfile::tempdir().unwrap();
        let project = temp.path().join("project");
        std::fs::create_dir_all(&project).unwrap();
        std::fs::write(project.join("owned.txt"), "before\n").unwrap();
        std::fs::write(project.join("unrelated.txt"), "original\n").unwrap();
        let shadow = Shadow::new(&temp.path().join("code"), &project);
        let before = shadow.snapshot().await.unwrap();
        std::fs::write(project.join("owned.txt"), "helper\n").unwrap();
        std::fs::write(project.join("created.txt"), "helper-created\n").unwrap();
        let after = shadow.snapshot().await.unwrap();
        std::fs::write(project.join("unrelated.txt"), "editor\n").unwrap();
        std::fs::write(project.join("outside-turn.txt"), "keep\n").unwrap();
        std::fs::write(project.join("owned.txt"), "new editor save\n").unwrap();
        let error = shadow.restore_between(&before, &after).await.unwrap_err();
        assert!(error.contains("owned.txt"), "{error}");
        assert!(
            project.join("created.txt").exists(),
            "preflight every file before mutation"
        );
        assert_eq!(
            std::fs::read_to_string(project.join("owned.txt")).unwrap(),
            "new editor save\n"
        );

        std::fs::write(project.join("owned.txt"), "helper\n").unwrap();
        assert_eq!(
            shadow.restore_between(&before, &after).await.unwrap(),
            ["created.txt", "owned.txt"]
        );
        assert_eq!(
            std::fs::read_to_string(project.join("owned.txt")).unwrap(),
            "before\n"
        );
        assert_eq!(
            std::fs::read_to_string(project.join("unrelated.txt")).unwrap(),
            "editor\n"
        );
        assert!(project.join("outside-turn.txt").exists());
        assert!(!project.join("created.txt").exists());
    }

    #[tokio::test]
    async fn multi_turn_restore_checks_intervening_edits_and_literal_names() {
        let temp = tempfile::tempdir().unwrap();
        let project = temp.path().join("project");
        std::fs::create_dir_all(&project).unwrap();
        std::fs::write(project.join("[ab].txt"), "original\n").unwrap();
        std::fs::write(project.join("a.txt"), "unrelated\n").unwrap();
        let shadow = Shadow::new(&temp.path().join("code"), &project);
        let before = shadow.snapshot().await.unwrap();
        std::fs::write(project.join("[ab].txt"), "first turn\n").unwrap();
        let first = shadow.snapshot().await.unwrap();
        std::fs::write(project.join("[ab].txt"), "between turns\n").unwrap();
        let intervening = shadow.snapshot().await.unwrap();
        std::fs::write(project.join("[ab].txt"), "second turn\n").unwrap();
        let second = shadow.snapshot().await.unwrap();
        let error = shadow
            .restore_spans(&[
                (before.clone(), first.clone()),
                (intervening, second.clone()),
            ])
            .await
            .unwrap_err();
        assert!(error.contains("between"), "{error}");
        assert_eq!(
            std::fs::read_to_string(project.join("[ab].txt")).unwrap(),
            "second turn\n"
        );
        let restored = shadow
            .restore_spans(&[(before, first.clone()), (first, second)])
            .await
            .unwrap();
        assert_eq!(restored, ["[ab].txt"]);
        assert_eq!(
            std::fs::read_to_string(project.join("[ab].txt")).unwrap(),
            "original\n"
        );
        assert_eq!(
            std::fs::read_to_string(project.join("a.txt")).unwrap(),
            "unrelated\n"
        );
    }

    #[tokio::test]
    async fn big_new_files_stay_out_of_snapshots_and_restores() {
        let temp = tempfile::tempdir().unwrap();
        let project = temp.path().join("project");
        std::fs::create_dir_all(&project).unwrap();
        std::fs::write(project.join("small.bin"), vec![1_u8; 1024]).unwrap();
        std::fs::write(
            project.join("big.bin"),
            vec![2_u8; usize::try_from(MAX_UNTRACKED_FILE_BYTES).unwrap() + 1],
        )
        .unwrap();
        let shadow = Shadow::new(&temp.path().join("code"), &project);
        let tree = shadow.snapshot().await.unwrap();
        let listed = shadow
            .run(&["ls-tree", "-r", "--name-only", &tree])
            .await
            .unwrap();
        let names: Vec<&str> = listed.lines().collect();
        assert_eq!(names, ["small.bin"], "{listed}");
        // The big file is neither saved nor brought back.
        std::fs::remove_file(project.join("big.bin")).unwrap();
        std::fs::write(project.join("small.bin"), vec![3_u8; 8]).unwrap();
        assert_eq!(shadow.restore(&tree).await.unwrap(), ["small.bin"]);
        assert!(!project.join("big.bin").exists());
    }

    #[tokio::test]
    async fn a_folder_with_a_great_many_files_still_gets_its_snapshot() {
        let temp = tempfile::tempdir().unwrap();
        let project = temp.path().join("project");
        std::fs::create_dir_all(&project).unwrap();
        // More than 4 MiB of file names: once past what one bounded git call holds.
        let long = "n".repeat(200);
        let count = 22_000;
        for index in 0..count {
            std::fs::write(project.join(format!("{long}-{index:05}")), b"").unwrap();
        }
        std::fs::write(
            project.join("big.bin"),
            vec![2_u8; usize::try_from(MAX_UNTRACKED_FILE_BYTES).unwrap() + 1],
        )
        .unwrap();
        let shadow = Shadow::new(&temp.path().join("code"), &project);
        let tree = shadow.snapshot().await.unwrap();
        assert_eq!(tree.len(), 40);
        // The small files are tracked now; only the large one is still new.
        assert_eq!(shadow.large_untracked().await.unwrap(), ["big.bin"]);
        assert_eq!(shadow.snapshot().await.unwrap(), tree);
    }

    #[tokio::test]
    async fn a_real_repository_keeps_its_own_index_and_status() {
        let repo = super::super::git::tests::repository();
        let data = tempfile::tempdir().unwrap();
        let shadow = Shadow::new(data.path(), repo.path());
        std::fs::write(repo.path().join("extra.txt"), "x\n").unwrap();
        let tree = shadow.snapshot().await.unwrap();
        let status = super::super::git::status(repo.path())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(status.files.len(), 1, "{:?}", status.files);
        assert_eq!(status.files[0].path, "extra.txt");
        assert_eq!(
            status.files[0].unstaged,
            sovra_core::code::FileState::Untracked,
            "the shadow never stages into the project's index"
        );
        std::fs::remove_file(repo.path().join("extra.txt")).unwrap();
        assert_eq!(shadow.restore(&tree).await.unwrap(), ["extra.txt"]);
    }
}

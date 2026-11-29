//! Whole-folder snapshots in a shadow git repository, as `OpenCode` keeps them: a bare
//! repository under the Code data directory whose work tree is the project folder.
//! The project's own `.git`, index and ignore rules are untouched (the shadow only
//! reads `.gitignore`), and it works in folders that aren't repositories at all.
//! A snapshot is a tree id; reverting restores every file that differs.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::time::Duration;

use sha2::{Digest as _, Sha256};

use super::git::git_env;

/// Snapshots scan the whole folder; a big one takes a while the first time.
const SNAPSHOT_TIMEOUT: Duration = Duration::from_secs(120);
/// Files restored per `git checkout` call, to keep the command line short.
const RESTORE_BATCH: usize = 200;

/// The shadow repository for one project folder.
#[derive(Debug, Clone)]
pub(super) struct Shadow {
    git_dir: PathBuf,
    work_tree: PathBuf,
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
        Self {
            git_dir: data.join("snapshot").join(&hash[..16]),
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

    /// Records the folder as it is now and returns the tree id.
    pub(super) async fn snapshot(&self) -> Result<String, String> {
        self.ensure().await?;
        self.run(&["add", "--all", "--", "."]).await?;
        Ok(self.run(&["write-tree"]).await?.trim().to_owned())
    }

    /// Makes the folder match `tree` for every path that differs from the folder's
    /// current state. Returns the restored paths.
    pub(super) async fn restore(&self, tree: &str) -> Result<Vec<String>, String> {
        let now = self.snapshot().await?;
        if now == tree {
            return Ok(Vec::new());
        }
        let diff = self
            .run(&["diff-tree", "-r", "--name-status", "-z", tree, &now])
            .await?;
        let mut delete = Vec::new();
        let mut checkout = Vec::new();
        let mut fields = diff.split('\0').filter(|f| !f.is_empty());
        while let (Some(status), Some(path)) = (fields.next(), fields.next()) {
            match status.as_bytes().first() {
                // Added since `tree`: it must go.
                Some(b'A') => delete.push(path.to_owned()),
                _ => checkout.push(path.to_owned()),
            }
        }
        for batch in checkout.chunks(RESTORE_BATCH) {
            let mut args = vec!["checkout", tree, "--"];
            args.extend(batch.iter().map(String::as_str));
            self.run(&args).await?;
        }
        for path in &delete {
            let full = self.work_tree.join(path);
            if let Err(error) = tokio::fs::remove_file(&full).await
                && error.kind() != std::io::ErrorKind::NotFound
            {
                return Err(format!("Could not remove {path}: {error}"));
            }
        }
        let mut restored = checkout;
        restored.extend(delete);
        restored.sort();
        Ok(restored)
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

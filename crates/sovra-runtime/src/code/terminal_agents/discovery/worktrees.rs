//! Each project's worktrees as Git last listed them, and how to tell without Git
//! that a list still holds.
//!
//! A scan runs every few seconds, and worktrees come and go a few times a day.
//! Starting Git for a hundred projects over and over cost far more than the rest of
//! the scan. The list only depends on a few small files, so a look at their times
//! says whether Git has anything new to tell. Anything the person does asks Git
//! again.
use super::super::stamp::Stamp;
use sovra_core::code::GitWorktree;
use std::{
    collections::BTreeMap,
    fs::{self, File, Metadata},
    io::Read as _,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

/// How long a list is used before the repository is looked at.
const TRUSTED: Duration = Duration::from_secs(30);
/// How long a list is used at most while the repository looks the same. Git also
/// goes by settings that are not looked at here, such as whose folders it trusts.
const LONGEST: Duration = Duration::from_mins(10);

/// The lists, shared by one scan after another.
#[derive(Clone, Default)]
pub(in crate::code::terminal_agents) struct Trees(Arc<Mutex<BTreeMap<PathBuf, Listed>>>);

#[derive(Clone)]
struct Listed {
    /// When Git gave this list.
    asked: Instant,
    /// When it was last seen to hold.
    looked: Instant,
    /// `None` when only Git can tell whether it still holds.
    marks: Option<Marks>,
    trees: Vec<GitWorktree>,
}

pub(super) enum Look {
    /// The list still holds.
    Same(Vec<GitWorktree>),
    /// Git has to be asked. The marks were taken before that, so a change made
    /// while Git answers is seen at the next look.
    Ask(Option<Marks>),
}

impl Trees {
    fn lists(&self) -> MutexGuard<'_, BTreeMap<PathBuf, Listed>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The list, if it was seen to hold a moment ago.
    pub(super) fn recent(&self, folder: &Path) -> Option<Vec<GitWorktree>> {
        let lists = self.lists();
        let kept = lists.get(folder)?;
        (kept.looked.elapsed() < TRUSTED).then(|| kept.trees.clone())
    }

    /// Whether the list still holds; with `fresh` Git is asked either way. This
    /// reads the disk, so never call it on a runtime worker.
    pub(super) fn look(&self, folder: &Path, fresh: bool) -> Look {
        let kept = self.lists().get(folder).cloned();
        if !fresh
            && let Some(kept) = kept
            && kept.asked.elapsed() < LONGEST
            && kept.holds()
        {
            if let Some(kept) = self.lists().get_mut(folder) {
                kept.looked = Instant::now();
            }
            return Look::Same(kept.trees);
        }
        Look::Ask(Marks::of(folder))
    }

    pub(super) fn put(&self, folder: PathBuf, marks: Option<Marks>, trees: Vec<GitWorktree>) {
        let now = Instant::now();
        let mut lists = self.lists();
        lists.retain(|_, kept| now.duration_since(kept.looked) < LONGEST);
        lists.insert(
            folder,
            Listed {
                asked: now,
                looked: now,
                marks,
                trees,
            },
        );
    }

    /// Lets every list get older, for a test that cannot wait.
    #[cfg(test)]
    pub(super) fn pass(&self, time: Duration) {
        for kept in self.lists().values_mut() {
            kept.asked = kept.asked.checked_sub(time).unwrap();
            kept.looked = kept.looked.checked_sub(time).unwrap();
        }
    }
}

impl Listed {
    fn holds(&self) -> bool {
        self.marks.as_ref().is_some_and(Marks::same)
            // A worktree's folder that was deleted or moved by hand leaves the
            // repository as it was. The first one listed is the repository itself.
            && self.trees.iter().skip(1).all(|tree| {
                tree.locked || Path::new(&tree.path).join(".git").exists() != tree.prunable
            })
    }
}

/// The files that say which worktrees a folder's repository has and which branch
/// each is on, and what they looked like. `None` stands for one that was not there.
#[derive(Clone, Default)]
pub(super) struct Marks(Vec<(PathBuf, Option<Stamp>)>);

impl Marks {
    /// `None` while one of the files was written so recently that its next change
    /// may not show.
    fn of(folder: &Path) -> Option<Self> {
        let mut marks = Self::default();
        if let Some(repository) = marks.find(folder) {
            marks.repository(&repository);
        }
        marks
            .0
            .iter()
            .all(|(_, stamp)| stamp.is_none_or(|stamp| stamp.settled()))
            .then_some(marks)
    }

    fn same(&self) -> bool {
        self.0
            .iter()
            .all(|(path, before)| fs::metadata(path).ok().as_ref().map(Stamp::new) == *before)
    }

    fn add(&mut self, path: PathBuf) -> Option<Metadata> {
        let info = fs::metadata(&path).ok();
        self.0.push((path, info.as_ref().map(Stamp::new)));
        info
    }

    /// Finds the repository around `folder` as Git does. A repository made closer
    /// by later is a change too.
    fn find(&mut self, folder: &Path) -> Option<PathBuf> {
        for at in folder.ancestors() {
            let inside = at.join(".git");
            // The times of a `.git` folder change with everything Git does.
            if fs::metadata(&inside).is_ok_and(|info| info.is_dir()) {
                if self.add(inside.join("HEAD")).is_some() {
                    return Some(inside);
                }
            } else if self.add(inside.clone()).is_some() {
                // A linked worktree or a submodule keeps its repository elsewhere.
                return Some(at.join(line(&inside)?.strip_prefix("gitdir:")?.trim_start()));
            }
            // A repository without files of its own is the folder itself.
            if self.add(at.join("HEAD")).is_some() && at.join("objects").is_dir() {
                return Some(at.to_owned());
            }
        }
        None
    }

    fn repository(&mut self, own: &Path) {
        // A linked worktree says where the repository it belongs to is.
        let shared = line(&own.join("commondir")).map_or(own.to_owned(), |to| own.join(to));
        // Which branch is checked out is in `HEAD`, or in the tables of a repository
        // that keeps its branches in those.
        let tables = Path::new("reftable").join("tables.list");
        self.add(shared.join("HEAD"));
        let in_tables = self.add(shared.join(&tables)).is_some();
        let linked = shared.join("worktrees");
        self.add(linked.clone());
        for tree in fs::read_dir(linked).into_iter().flatten().flatten() {
            let tree = tree.path();
            self.add(tree.join("HEAD"));
            self.add(tree.join("gitdir"));
            self.add(tree.join("locked"));
            if in_tables {
                self.add(tree.join(&tables));
            }
        }
    }
}

/// The one line of a small file Git points somewhere with.
fn line(path: &Path) -> Option<String> {
    if !fs::metadata(path).ok()?.is_file() {
        return None;
    }
    let mut text = String::new();
    File::open(path)
        .ok()?
        .take(16 * 1024)
        .read_to_string(&mut text)
        .ok()?;
    text.truncate(text.trim_end_matches(['\n', '\r']).len());
    Some(text)
}

#[cfg(test)]
mod tests {
    use super::{
        super::{
            super::testing::{age, git, git_starts},
            Scopes, scopes,
        },
        *,
    };

    /// Longer than a list is used without a look, and shorter than at most.
    const A_WHILE: Duration = Duration::from_secs(31);

    struct Place {
        _temp: tempfile::TempDir,
        root: PathBuf,
        projects: Vec<(PathBuf, String)>,
        trees: Trees,
    }

    impl Place {
        /// A repository with a linked worktree and a folder in it, one without other
        /// worktrees, one with its files elsewhere, one without files of its own and
        /// a plain folder.
        fn new() -> Self {
            let temp = tempfile::tempdir().unwrap();
            let root = temp.path().canonicalize().unwrap();
            let folder = |name: &str| {
                let folder = root.join(name);
                fs::create_dir_all(&folder).unwrap();
                folder
            };
            let store = folder("store");
            git(&store, &["init", "--quiet", "--initial-branch=main"]);
            folder("store/app");
            fs::write(store.join("app/one"), "1").unwrap();
            git(&store, &["add", "."]);
            git(&store, &["commit", "--quiet", "-m", "First"]);
            git(
                &store,
                &["worktree", "add", "--quiet", "-b", "fix", "../fix"],
            );
            git(
                &folder("single"),
                &["init", "--quiet", "--initial-branch=main"],
            );
            git(
                &folder("apart"),
                &[
                    "init",
                    "--quiet",
                    "--initial-branch=main",
                    "--separate-git-dir=../apart-git",
                ],
            );
            git(
                &folder("bare"),
                &["init", "--quiet", "--bare", "--initial-branch=main"],
            );
            folder("plain/inside");
            let projects = [
                "store",
                "store/app",
                "fix",
                "single",
                "apart",
                "bare",
                "plain/inside",
            ]
            .map(|name| {
                (
                    root.join(name),
                    root.join(name).to_str().unwrap().to_owned(),
                )
            })
            .to_vec();
            age(&root);
            Self {
                _temp: temp,
                root,
                projects,
                trees: Trees::default(),
            }
        }

        async fn look(&self, fresh: bool) -> Scopes {
            scopes(&self.projects, &self.trees, fresh).await
        }

        /// What Git says now, from lists nobody kept.
        async fn truth(&self) -> Scopes {
            let found = scopes(&self.projects, &Trees::default(), false).await;
            git_starts();
            found
        }
    }

    #[tokio::test]
    async fn folders_in_which_nothing_changed_start_git_once() {
        let place = Place::new();
        let first = place.look(false).await;
        assert_eq!(git_starts(), 7);
        let app = place.root.join("fix/app");
        assert_eq!(first.roots[&app], place.projects[1].1);
        for _ in 0..12 {
            place.trees.pass(A_WHILE);
            assert_eq!(place.look(false).await, first);
        }
        assert_eq!(git_starts(), 0);
        // What the person does asks Git, and so does a list that is ten minutes old.
        assert_eq!(place.look(true).await, first);
        assert_eq!(git_starts(), 7);
        place.trees.pass(LONGEST);
        assert_eq!(place.look(false).await, first);
        assert_eq!(git_starts(), 7);
    }

    #[tokio::test]
    async fn every_change_to_a_repository_shows_at_the_next_look() {
        let place = Place::new();
        let at = |name: &str| place.root.join(name);
        let tables = [
            "init",
            "--quiet",
            "--ref-format=reftable",
            "--initial-branch=main",
        ];
        let changes: [(&str, usize, &dyn Fn()); 12] = [
            ("another branch in the repository", 3, &|| {
                git(&at("store"), &["switch", "--quiet", "-c", "next"]);
            }),
            ("another branch in the worktree", 3, &|| {
                git(&at("fix"), &["switch", "--quiet", "-c", "again"]);
            }),
            ("a new worktree", 3, &|| {
                git(
                    &at("store"),
                    &["worktree", "add", "--quiet", "-b", "two", "../two"],
                );
            }),
            ("a worktree that moved", 3, &|| {
                git(&at("store"), &["worktree", "move", "../two", "../moved"]);
            }),
            ("a worktree whose folder was deleted by hand", 3, &|| {
                fs::remove_dir_all(at("moved")).unwrap();
            }),
            ("a worktree whose folder came back", 3, &|| {
                fs::create_dir(at("moved")).unwrap();
                let back = format!("gitdir: {}", at("store/.git/worktrees/two").display());
                fs::write(at("moved/.git"), back).unwrap();
            }),
            ("a worktree that was removed", 3, &|| {
                git(&at("store"), &["worktree", "remove", "--force", "../moved"]);
            }),
            ("a first worktree", 1, &|| {
                git(
                    &at("single"),
                    &["commit", "--quiet", "--allow-empty", "-m", "First"],
                );
                git(
                    &at("single"),
                    &["worktree", "add", "--quiet", "-b", "three", "../three"],
                );
            }),
            ("a repository around a folder", 1, &|| {
                git(&at("plain"), &["init", "--quiet", "--initial-branch=main"]);
            }),
            ("a repository closer by", 1, &|| {
                git(
                    &at("plain/inside"),
                    &["init", "--quiet", "--initial-branch=other"],
                );
            }),
            ("a repository that is gone", 1, &|| {
                fs::remove_dir_all(at("plain/inside/.git")).unwrap();
            }),
            ("a worktree of a repository without files", 1, &|| {
                git(&at("bare"), &["fetch", "--quiet", "../store", "next:main"]);
                git(
                    &at("bare"),
                    &["worktree", "add", "--quiet", "../five", "main"],
                );
            }),
        ];
        for (change, asked, make) in changes {
            age(&place.root);
            let before = place.look(true).await;
            place.trees.pass(A_WHILE);
            git_starts();
            assert_eq!(place.look(false).await, before, "before {change}");
            assert_eq!(git_starts(), 0, "before {change}");

            make();
            let truth = place.truth().await;
            assert_ne!(truth, before, "Git says nothing new about {change}");
            place.trees.pass(A_WHILE);
            assert_eq!(place.look(false).await, truth, "{change}");
            assert_eq!(git_starts(), asked, "{change}");
        }

        // A repository that keeps its branches in tables never writes `HEAD` again.
        fs::remove_dir_all(at("plain/.git")).unwrap();
        let known = std::process::Command::new("git")
            .arg("-C")
            .arg(at("plain"))
            .args(tables)
            .output()
            .unwrap();
        if known.status.success() {
            git(
                &at("plain"),
                &["commit", "--quiet", "--allow-empty", "-m", "First"],
            );
            git(
                &at("plain"),
                &["worktree", "add", "--quiet", "-b", "four", "../four"],
            );
            for folder in ["plain", "four"] {
                age(&place.root);
                place.look(true).await;
                git(
                    &at(folder),
                    &["switch", "--quiet", "-c", &format!("in-{folder}")],
                );
                place.trees.pass(A_WHILE);
                git_starts();
                let truth = place.truth().await;
                assert_eq!(place.look(false).await, truth, "tables in {folder}");
                assert_eq!(git_starts(), 1, "tables in {folder}");
            }
        }
    }

    #[tokio::test]
    async fn a_list_that_may_be_wrong_is_asked_for_again() {
        let place = Place::new();
        // Written a moment ago: the next change could leave the same times behind.
        git(
            &place.root.join("store"),
            &["switch", "--quiet", "-c", "next"],
        );
        place.look(false).await;
        place.trees.pass(A_WHILE);
        git_starts();
        place.look(false).await;
        assert_eq!(git_starts(), 3);

        // Git gave no answer. That says nothing about the folder.
        let config = place.root.join("bare/config");
        let right = fs::read(&config).unwrap();
        fs::write(&config, "[").unwrap();
        age(&place.root);
        place.look(true).await;
        fs::write(&config, right).unwrap();
        place.trees.pass(A_WHILE);
        git_starts();
        assert_eq!(place.look(false).await, place.truth().await);
        git_starts();
        place.trees.pass(A_WHILE);
        place.look(false).await;
        assert_eq!(git_starts(), 0);
    }
}

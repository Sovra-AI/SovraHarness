//! What "Run" means for a project, read off its manifest: a React app starts its dev
//! server, a Rust crate builds and runs, a Python project runs its entry or tests. The
//! helper does the work; this only names the button and writes the request. A web
//! project that says how it starts needs no helper: [`super::live_output::run_plan`].

use super::FolderEntry;

/// One way to run a project, chosen from the files in its folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RunKind {
    /// The button's label, two words at most.
    pub label: &'static str,
    /// What the helper is asked to do.
    pub request: &'static str,
}

const KINDS: &[(&str, RunKind)] = &[
    (
        "Cargo.toml",
        RunKind {
            label: "Build & run",
            request: "Build this Rust project with cargo and run it (for a library, run its tests instead). Fix build errors you caused. Show me the first lines of output and tell me in one line how to run it myself.",
        },
    ),
    (
        "package.json",
        RunKind {
            label: "Run",
            request: "Install this project's dependencies if they are missing (npm, pnpm, yarn or bun, whichever the lockfile says), then start it: the dev server for a web or React Native app, or its main entry otherwise, in the background. Tell me the URL or the command to see it running, in one line.",
        },
    ),
    (
        "pyproject.toml",
        RunKind {
            label: "Run",
            request: "Set up this Python project's virtual environment if needed (uv or venv), install its dependencies, then run its main entry, or its tests if it has no entry. Show me the first lines of output and tell me in one line how to run it myself.",
        },
    ),
    (
        "requirements.txt",
        RunKind {
            label: "Run",
            request: "Set up a virtual environment if needed, install requirements.txt, then run this project's main entry, or its tests if it has no entry. Show me the first lines of output and tell me in one line how to run it myself.",
        },
    ),
    (
        "go.mod",
        RunKind {
            label: "Build & run",
            request: "Build this Go module and run it (or run its tests for a library). Show me the first lines of output and tell me in one line how to run it myself.",
        },
    ),
    (
        "Makefile",
        RunKind {
            label: "Make",
            request: "Run this project's Makefile default target (or its run/build target), fix what breaks, and tell me in one line how to run it myself.",
        },
    ),
    (
        "index.html",
        RunKind {
            label: "Open",
            request: "Serve this folder on a local port in the background and tell me the URL to open in a browser.",
        },
    ),
];

/// The first manifest a folder holds, with the way to run it.
pub(super) fn manifest(entries: &[FolderEntry]) -> Option<(&'static str, RunKind)> {
    KINDS
        .iter()
        .find(|(name, _)| {
            entries
                .iter()
                .any(|entry| !entry.is_folder && entry.path.rsplit('/').next() == Some(*name))
        })
        .copied()
}

/// The run button for a folder, from the first manifest it holds; `None` when the
/// folder has nothing a button could start.
pub fn run_kind(entries: &[FolderEntry]) -> Option<RunKind> {
    manifest(entries).map(|(_, kind)| kind)
}

#[cfg(test)]
mod tests {
    use super::{FolderEntry, run_kind};

    fn file(path: &str) -> FolderEntry {
        FolderEntry {
            path: path.into(),
            is_folder: false,
        }
    }

    #[test]
    fn the_manifest_picks_the_button() {
        assert_eq!(
            run_kind(&[file("Cargo.toml")]).map(|k| k.label),
            Some("Build & run")
        );
        assert_eq!(
            run_kind(&[file("package.json")]).map(|k| k.label),
            Some("Run")
        );
        assert_eq!(
            run_kind(&[file("index.html")]).map(|k| k.label),
            Some("Open")
        );
        // A Rust workspace that also ships a package.json builds first.
        assert_eq!(
            run_kind(&[file("package.json"), file("Cargo.toml")]).map(|k| k.label),
            Some("Build & run")
        );
        assert_eq!(run_kind(&[file("README.md")]), None);
        assert_eq!(
            run_kind(&[FolderEntry {
                path: "Cargo.toml".into(),
                is_folder: true,
            }]),
            None
        );
    }
}

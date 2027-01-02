//! A project's starting point: the first saved state of a folder that has none, so
//! each agent can be given its own copy of it. The rules and the words live here;
//! the runtime counts the files and does the saving.
//!
//! A person who has never heard of version history must be able to read every
//! sentence in this file. None of them names the tool underneath.

/// The most files a starting point may hold. More than this is almost always a
/// folder full of projects, a home folder, or a download folder.
pub const MAX_FILES: usize = 20_000;
/// The most a starting point may hold in bytes: every agent's copy is made from it.
pub const MAX_BYTES: u64 = 1024 * 1024 * 1024;
/// What the saved state is called in the project's history.
pub const NOTE: &str = "Starting point saved by Sovra";
/// Who a starting point is saved as when the person has told this computer no name.
pub const SAVED_BY: (&str, &str) = ("Sovra", "sovra@localhost");

/// Names that usually hold a password or a private key. A starting point leaves
/// them out, and they stay out of everything saved in the project afterwards:
/// what is saved once is hard to take back, and a project is often shared later.
/// Written the way a project's own list of files to leave out is written; the
/// `!` lines keep the harmless examples that carry no real password.
pub const PRIVATE: &[&str] = &[
    ".env",
    ".env.*",
    "!.env.example",
    "!.env.sample",
    "!.env.template",
    "*.pem",
    "*.p12",
    "*.pfx",
    "id_rsa*",
    "id_ed25519*",
    ".npmrc",
    ".netrc",
    ".pypirc",
    ".aws/",
    ".ssh/",
];

/// Folders directly inside the home folder that hold a person's things in
/// general, by the names the common systems give them in English.
const PERSONAL: &[&str] = &[
    "desktop",
    "documents",
    "downloads",
    "pictures",
    "music",
    "videos",
    "movies",
    "public",
    "library",
    "applications",
];

/// Whether `dir` is a place where many things are kept rather than one project:
/// the top of the disk, the home folder or a folder above it, one of the home
/// folder's own general folders (Desktop, Documents, Downloads…), or a hidden
/// settings folder directly inside it. Both paths must be resolved already.
///
/// With no known home folder only the top of the disk can be told.
pub fn not_a_project(dir: &std::path::Path, home: Option<&std::path::Path>) -> bool {
    if dir.parent().is_none() {
        return true;
    }
    let Some(home) = home else {
        return false;
    };
    if home.starts_with(dir) {
        // The home folder itself, or a folder that holds it.
        return true;
    }
    if dir.parent() != Some(home) {
        return false;
    }
    dir.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| {
            name.starts_with('.') || PERSONAL.contains(&name.to_lowercase().as_str())
        })
}

/// Asked when someone starts an agent in a folder where another one is working and
/// the new one cannot have its own copy. The two answers start it anyway or wait.
pub const BUSY_QUESTION: &str = "Another session is working here. Start anyway, or wait?";

/// What to do when an agent wants its own copy of a folder that has no starting
/// point yet.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum StartingPoint {
    /// Ask the person first: nothing is saved and nothing starts until they answer
    /// ([`super::CodeEvent::StartingPointNeeded`]).
    #[default]
    Ask,
    /// The person was asked and said yes to this: save it, then start.
    Save(Agreed),
    /// Nobody is there to ask (a phone): say why it cannot start.
    Never,
}

/// What the person was shown, and chose, about the files that hold something that
/// looks like a password or key ([`super::secret_files`]). Paths from the top of the
/// project.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Agreed {
    /// Left out of this and of every later save.
    pub left_out: Vec<String>,
    /// Saved all the same, because the person ticked them.
    pub included: Vec<String>,
}

impl Agreed {
    /// Whether the person was asked about every one of `found`.
    #[must_use]
    pub fn covers(&self, found: &[String]) -> bool {
        found
            .iter()
            .all(|path| self.left_out.contains(path) || self.included.contains(path))
    }

    /// Those of `found` the person did not choose to save.
    #[must_use]
    pub fn not_included(&self, found: Vec<String>) -> Vec<String> {
        found
            .into_iter()
            .filter(|path| !self.included.contains(path))
            .collect()
    }
}

/// Said with the question when files that look private would be left out.
pub fn private_note(private: usize) -> Option<String> {
    match private {
        0 => None,
        1 => Some(
            "1 file that looks private, such as .env, is left out of sessions' copies.".to_owned(),
        ),
        private => Some(format!(
            "{} files that look private, such as .env, are left out of sessions' copies.",
            grouped(private)
        )),
    }
}

/// The question, with the number of files that would be saved.
pub fn question(files: usize) -> String {
    let holds = match files {
        0 => "it is empty so far".to_owned(),
        1 => "1 file".to_owned(),
        files => format!("{} files", grouped(files)),
    };
    format!(
        "To give each session its own copy, Sovra needs to save a starting point of this folder ({holds}). Save it?"
    )
}

/// `20000` as `20,000`.
fn grouped(number: usize) -> String {
    let digits = number.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

/// Why an agent cannot be given its own copy of a folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NoCopy {
    /// The folder is part of another project, named here by its folder, and that
    /// project has nothing saved either. Saving here would save all of that one.
    InsideAnotherProject {
        project: String,
    },
    TooManyFiles,
    TooBig,
    /// A place where many things are kept ([`not_a_project`]).
    NotAProject,
    /// The folder holds other projects that keep a history of their own. Their
    /// files would not be in the starting point, so an agent's copy would hold
    /// empty folders where they are.
    HoldsOtherProjects,
    /// There is no starting point and nobody to ask ([`StartingPoint::Never`]).
    NothingSaved,
}

impl NoCopy {
    /// The refusal in plain words, with what to do instead.
    pub fn words(&self) -> String {
        const INSTEAD: &str = "or start the session without its own copy";
        match self {
            Self::InsideAnotherProject { project } => format!(
                "This folder is part of the project {project}, which has no starting point saved yet. Start a session in {project} itself first, {INSTEAD}."
            ),
            Self::TooManyFiles => format!(
                "This folder has more than {} files, which is too many to save as a starting point. Choose the folder of one project instead of a folder that holds many, {INSTEAD}.",
                grouped(MAX_FILES)
            ),
            Self::TooBig => format!(
                "This folder holds more than 1 GB, which is too much to save as a starting point. Move large files such as videos and downloads out of it, {INSTEAD}."
            ),
            Self::NotAProject => format!(
                "This folder is a place where many of your files or settings are kept, not one project. Make or choose a folder for one project, {INSTEAD}."
            ),
            Self::HoldsOtherProjects => format!(
                "This folder holds other projects. Choose the folder of one project, {INSTEAD}."
            ),
            Self::NothingSaved => {
                "This folder has no starting point saved yet, so a session can't have its own copy of it. Start the session in the project itself. Or, at the computer, start one with its own copy and say yes when Sovra asks to save a starting point.".to_owned()
            }
        }
    }
}

/// Whether a folder with this many files and bytes may be saved as a starting point.
pub fn within_limits(files: usize, bytes: u64) -> Result<(), NoCopy> {
    if files > MAX_FILES {
        Err(NoCopy::TooManyFiles)
    } else if bytes > MAX_BYTES {
        Err(NoCopy::TooBig)
    } else {
        Ok(())
    }
}

/// Said on a paired phone that answers the question before a starting point for the
/// person. The question stays open on the computer.
pub const SAVE_AT_THE_COMPUTER: &str = "Saving a starting point puts this folder's files into the project's history. Answer this on the computer.";

/// Said when saving a starting point did not work. Whatever was begun is undone.
pub const SAVE_FAILED: &str = "Couldn't save a starting point of this folder, so nothing in it was changed. Close other programs that are writing in it and try again, or start the session without its own copy.";

/// Said when a copy could not be made for a reason only the log can explain. The
/// tool's own words go to the log, never to the person.
pub const COPY_FAILED: &str = "Couldn't make a copy of the project for this session. Start it again without its own copy, and the session works in the project itself.";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_question_names_how_much_would_be_saved() {
        assert_eq!(
            question(12),
            "To give each session its own copy, Sovra needs to save a starting point of this folder (12 files). Save it?"
        );
        assert!(question(1).contains("(1 file)"));
        assert!(question(0).contains("(it is empty so far)"));
        assert!(question(12_345).contains("(12,345 files)"));
        assert!(question(1_000_000).contains("(1,000,000 files)"));
    }

    #[test]
    fn a_folder_that_is_too_much_is_refused_and_the_edge_is_allowed() {
        assert_eq!(within_limits(MAX_FILES, MAX_BYTES), Ok(()));
        assert_eq!(within_limits(0, 0), Ok(()));
        assert_eq!(within_limits(MAX_FILES + 1, 0), Err(NoCopy::TooManyFiles));
        assert_eq!(within_limits(3, MAX_BYTES + 1), Err(NoCopy::TooBig));
    }

    #[test]
    fn no_refusal_uses_a_word_only_a_programmer_knows() {
        let said = [
            NoCopy::InsideAnotherProject {
                project: "garden".into(),
            }
            .words(),
            NoCopy::TooManyFiles.words(),
            NoCopy::TooBig.words(),
            NoCopy::NotAProject.words(),
            NoCopy::HoldsOtherProjects.words(),
            NoCopy::NothingSaved.words(),
            question(3),
            BUSY_QUESTION.to_owned(),
            COPY_FAILED.to_owned(),
            SAVE_FAILED.to_owned(),
            private_note(1).unwrap_or_default(),
            private_note(2_000).unwrap_or_default(),
        ];
        for words in said {
            let lower = words.to_lowercase();
            for jargon in ["commit", "git", "repositor", "worktree", "branch", "agent"] {
                assert!(!lower.contains(jargon), "{jargon} in: {words}");
            }
            assert!(words.ends_with(['.', '?']), "{words}");
        }
        assert!(NoCopy::TooManyFiles.words().contains("20,000 files"));
        assert!(
            NoCopy::InsideAnotherProject {
                project: "garden".into()
            }
            .words()
            .contains("Start a session in garden itself first")
        );
    }

    #[test]
    fn a_place_where_many_things_are_kept_is_not_a_project() {
        use std::path::Path;
        let home = Some(Path::new("/home/ada"));
        for place in [
            "/",
            "/home",
            "/home/ada",
            "/home/ada/Desktop",
            "/home/ada/Documents",
            "/home/ada/downloads",
            "/home/ada/Pictures",
            "/home/ada/Movies",
            "/home/ada/.ssh",
            "/home/ada/.config",
        ] {
            assert!(not_a_project(Path::new(place), home), "{place}");
        }
        for project in [
            "/home/ada/garden",
            "/home/ada/Documents/garden",
            "/home/ada/Desktop/shop site",
            "/home/ada/.config/nvim",
            "/home/bob/Desktop",
            "/srv/projects/garden",
            "/home/adam",
        ] {
            assert!(!not_a_project(Path::new(project), home), "{project}");
        }
        // With no home folder known, only the top of the disk can be told.
        assert!(not_a_project(Path::new("/"), None));
        assert!(!not_a_project(Path::new("/home/ada/Desktop"), None));
    }

    #[test]
    fn private_files_left_out_are_counted_in_plain_words() {
        assert_eq!(private_note(0), None);
        assert!(private_note(1).is_some_and(|note| note.starts_with("1 file that looks private,")));
        assert!(private_note(3).is_some_and(|note| note.starts_with("3 files that look private")));
        // The examples that carry no real password are kept.
        assert!(PRIVATE.contains(&".env") && PRIVATE.contains(&"!.env.example"));
    }
}

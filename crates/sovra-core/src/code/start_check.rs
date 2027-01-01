//! Why **Start** is not available yet, in one plain sentence, and the questions a
//! start can ask first. Every place an agent is started from says the same thing,
//! because the words and the order of the checks live here.

use super::engine::{HelperAction, HelperRow, HelperState};
use super::secret_files;
use super::starting_point::{self, Agreed, BUSY_QUESTION};

/// What a person has filled in where an agent is started.
#[derive(Debug, Clone, Copy)]
pub struct StartForm<'a> {
    /// What the agent should do, as typed.
    pub prompt: &'a str,
    /// The folder it will work in, if one is chosen or typed.
    pub folder: Option<&'a str>,
    /// Who does the work, as listed under "Who does the work". `None` while Sovra
    /// has not looked for helpers yet: nothing is known against the choice.
    pub helper: Option<&'a HelperRow>,
    /// A question about this start is open and has not been answered.
    pub question_open: bool,
}

/// The one thing missing before an agent can start.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotReady {
    /// A question is open; it is answered first.
    Question,
    NoRequest,
    NoFolder,
    /// The chosen helper needs something first.
    Helper {
        name: &'static str,
        state: HelperState,
        action: Option<HelperAction>,
    },
}

/// What is missing, the first thing first. `None` when Start works.
pub fn not_ready(form: &StartForm<'_>) -> Option<NotReady> {
    if form.question_open {
        return Some(NotReady::Question);
    }
    if form.prompt.trim().is_empty() {
        return Some(NotReady::NoRequest);
    }
    if form.folder.is_none_or(|folder| folder.trim().is_empty()) {
        return Some(NotReady::NoFolder);
    }
    match form.helper {
        Some(row) if row.state != HelperState::Ready => Some(NotReady::Helper {
            name: row.name,
            state: row.state,
            action: row.action,
        }),
        Some(_) | None => None,
    }
}

impl NotReady {
    /// The reason under Start, with what to do.
    pub fn words(self) -> String {
        match self {
            Self::Question => "Answer the question above first.".to_owned(),
            Self::NoRequest => "Say what the session should do in the box above.".to_owned(),
            Self::NoFolder => "Choose the project folder the session should work in.".to_owned(),
            Self::Helper {
                name,
                state,
                action,
            } => {
                let why = match state {
                    HelperState::NeedsSignIn => format!("{name} needs sign-in first."),
                    HelperState::NotInstalled => format!("{name} is not on this computer yet."),
                    HelperState::Ready => format!("{name} is not ready yet."),
                };
                match action {
                    Some(action) => format!(
                        "{why} Press {}, or choose another helper.",
                        action.accessible_label(name)
                    ),
                    None => format!("{why} Choose another helper."),
                }
            }
        }
    }
}

/// A file that holds something that looks like a password or key, in the question
/// before a starting point is saved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SecretFile {
    /// From the top of the project.
    pub path: String,
    /// The person ticked it: save it all the same.
    pub include: bool,
}

/// A question asked before an agent starts. Nothing starts until it is answered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StartQuestion {
    CreateFolder {
        folder: String,
    },
    /// Its own copy needs a starting point saved first, holding `files` files.
    /// `busy`: another agent is working in the folder. `private`: how many files
    /// that look private would be left out. `secret`: the files left out for what is
    /// in them, each of which the person can include; `files` does not count them.
    /// `again`: the folder changed after the first yes.
    SaveStartingPoint {
        files: usize,
        busy: bool,
        private: usize,
        secret: Vec<SecretFile>,
        again: bool,
    },
    /// Another agent is working in the folder and this one would join it there.
    /// `reason` says why it cannot have its own copy, when that was tried.
    Busy {
        reason: Option<String>,
    },
    /// It cannot have its own copy, and nobody else is working in the folder.
    NoCopy {
        reason: String,
    },
}

/// One answer to a [`StartQuestion`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartAnswer {
    Create,
    /// Save the starting point, then start the agent in its own copy.
    Save,
    /// Start the agent in the project's own folder.
    WithoutCopy,
    /// Start nothing; the person's words stay in the box.
    Wait,
}

impl StartAnswer {
    /// A short name for control ids and tests.
    pub fn slug(self) -> &'static str {
        match self {
            Self::Create => "create",
            Self::Save => "save",
            Self::WithoutCopy => "without-copy",
            Self::Wait => "wait",
        }
    }
}

impl StartQuestion {
    /// The question itself.
    pub fn words(&self) -> String {
        match self {
            Self::CreateFolder { .. } => "Create this folder and start the session?".into(),
            Self::SaveStartingPoint { files, secret, .. } => {
                let included = secret.iter().filter(|file| file.include).count();
                starting_point::question(files + included)
            }
            Self::Busy { .. } => BUSY_QUESTION.to_owned(),
            Self::NoCopy { .. } => "Start it without its own copy?".to_owned(),
        }
    }

    /// What the person should know before answering, if anything.
    pub fn note(&self) -> Option<String> {
        match self {
            Self::CreateFolder { folder } => Some(folder.clone()),
            Self::SaveStartingPoint { again: true, .. } => {
                Some(secret_files::ASKED_AGAIN.to_owned())
            }
            Self::SaveStartingPoint { busy: true, .. } => Some(
                "Another session is working in this folder. Without its own copy, the two could change the same files at the same time."
                    .to_owned(),
            ),
            Self::SaveStartingPoint { busy: false, .. } => Some(
                "None of your files is changed or removed. Sovra only records how the folder looks now."
                    .to_owned(),
            ),
            Self::Busy { reason: None } => Some(
                "The two would work in the same folder and could change the same files at the same time."
                    .to_owned(),
            ),
            Self::Busy {
                reason: Some(reason),
            }
            | Self::NoCopy { reason } => Some(reason.clone()),
        }
    }

    /// What a starting point would leave out because it looks private, if anything.
    /// Said on a line of its own, before the answers.
    pub fn left_out(&self) -> Option<String> {
        match self {
            Self::SaveStartingPoint { private, .. } => starting_point::private_note(*private),
            Self::CreateFolder { .. } | Self::Busy { .. } | Self::NoCopy { .. } => None,
        }
    }

    /// The question about the starting point of a folder, from what Sovra found in it.
    /// `before` is the person's answer when they were asked already: a file they
    /// chose to include stays chosen.
    #[must_use]
    pub fn about_starting_point(
        files: usize,
        busy: bool,
        private: usize,
        secret: &[String],
        before: Option<&Agreed>,
    ) -> Self {
        Self::SaveStartingPoint {
            files,
            busy,
            private,
            secret: secret
                .iter()
                .map(|path| SecretFile {
                    path: path.clone(),
                    include: before.is_some_and(|agreed| agreed.included.contains(path)),
                })
                .collect(),
            again: before.is_some(),
        }
    }

    /// The files a starting point would leave out for what is in them.
    pub fn secret(&self) -> &[SecretFile] {
        match self {
            Self::SaveStartingPoint { secret, .. } => secret,
            Self::CreateFolder { .. } | Self::Busy { .. } | Self::NoCopy { .. } => &[],
        }
    }

    /// Ticks or unticks the file at `index` of [`Self::secret`].
    pub fn include(&mut self, index: usize, include: bool) {
        if let Self::SaveStartingPoint { secret, .. } = self
            && let Some(file) = secret.get_mut(index)
        {
            file.include = include;
        }
    }

    /// What a yes to this question agrees to, file by file.
    #[must_use]
    pub fn agreed(&self) -> Agreed {
        let chosen = |include: bool| {
            self.secret()
                .iter()
                .filter(|file| file.include == include)
                .map(|file| file.path.clone())
                .collect()
        };
        Agreed {
            left_out: chosen(false),
            included: chosen(true),
        }
    }

    /// Said above the files in [`Self::secret`], if there are any.
    pub fn secret_note(&self) -> Option<String> {
        secret_files::left_out_note(self.secret().len())
    }

    /// The answers, in the order they are offered, each with its button's words.
    /// The last one always starts nothing.
    pub fn answers(&self) -> Vec<(StartAnswer, &'static str)> {
        match self {
            Self::CreateFolder { .. } => vec![
                (StartAnswer::Create, "Create folder"),
                (StartAnswer::Wait, "Cancel"),
            ],
            Self::SaveStartingPoint { .. } => vec![
                (StartAnswer::Save, "Save a starting point"),
                (StartAnswer::WithoutCopy, "Start without its own copy"),
                (StartAnswer::Wait, "Cancel"),
            ],
            Self::Busy { .. } => vec![
                (StartAnswer::WithoutCopy, "Start anyway"),
                (StartAnswer::Wait, "Wait"),
            ],
            Self::NoCopy { .. } => vec![
                (StartAnswer::WithoutCopy, "Start without its own copy"),
                (StartAnswer::Wait, "Cancel"),
            ],
        }
    }
}

/// Whether a new agent gets its own copy when the person has not said: yes when
/// another agent is working in that folder, so the two cannot disturb each other.
/// `refused` is whether Sovra already found that this folder cannot be copied.
pub fn copy_by_default(busy: bool, refused: bool) -> bool {
    busy && !refused
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::code::engine::helper_rows;

    fn form<'a>(prompt: &'a str, folder: Option<&'a str>) -> StartForm<'a> {
        StartForm {
            prompt,
            folder,
            helper: None,
            question_open: false,
        }
    }

    #[test]
    fn start_names_the_first_thing_missing() {
        assert_eq!(not_ready(&form("Fix it", Some("/p"))), None);
        assert_eq!(
            not_ready(&form("  ", Some("/p"))),
            Some(NotReady::NoRequest)
        );
        assert_eq!(not_ready(&form("Fix it", None)), Some(NotReady::NoFolder));
        assert_eq!(
            not_ready(&form("Fix it", Some(" "))),
            Some(NotReady::NoFolder)
        );
        assert_eq!(
            not_ready(&StartForm {
                question_open: true,
                ..form("", None)
            }),
            Some(NotReady::Question)
        );
    }

    #[test]
    fn a_helper_that_is_not_ready_says_which_button_to_press() {
        let found = vec!["grok".to_owned()];
        let rows = helper_rows(&found, |id| id == "grok", false);
        let said = |id: Option<&str>| {
            let row = rows.iter().find(|row| row.id == id);
            not_ready(&StartForm {
                helper: row,
                ..form("Fix it", Some("/p"))
            })
            .map(NotReady::words)
        };
        assert_eq!(said(None), None, "Sovra's own helper is always ready");
        assert_eq!(
            said(Some("grok")).as_deref(),
            Some("Grok needs sign-in first. Press Sign in to Grok, or choose another helper.")
        );
        assert_eq!(
            said(Some("opencode")).as_deref(),
            Some(
                "OpenCode is not on this computer yet. Press Install OpenCode, or choose another helper."
            )
        );
        assert_eq!(
            said(Some("codex")).as_deref(),
            Some(
                "Codex is not on this computer yet. Press Set up Codex, or choose another helper."
            )
        );
    }

    #[test]
    fn every_question_ends_with_an_answer_that_starts_nothing() {
        let questions = [
            StartQuestion::about_starting_point(12, false, 0, &[], None),
            StartQuestion::about_starting_point(12, true, 2, &["config.js".into()], None),
            StartQuestion::Busy { reason: None },
            StartQuestion::Busy {
                reason: Some("This folder holds more than 1 GB.".into()),
            },
            StartQuestion::NoCopy {
                reason: "This folder holds more than 1 GB.".into(),
            },
        ];
        for question in &questions {
            let answers = question.answers();
            assert_eq!(
                answers.last().map(|(answer, _)| *answer),
                Some(StartAnswer::Wait)
            );
            assert!(question.words().ends_with('?'), "{question:?}");
            let said = format!(
                "{} {} {} {} {}",
                question.words(),
                question.note().unwrap_or_default(),
                question.left_out().unwrap_or_default(),
                question.secret_note().unwrap_or_default(),
                answers
                    .iter()
                    .map(|(_, label)| *label)
                    .collect::<Vec<_>>()
                    .join(" ")
            )
            .to_lowercase();
            for jargon in ["commit", "git", "repositor", "worktree", "branch", "agent"] {
                assert!(!said.contains(jargon), "{jargon} in: {said}");
            }
        }
        assert_eq!(
            questions[0].words(),
            "To give each session its own copy, Sovra needs to save a starting point of this folder (12 files). Save it?"
        );
        assert_eq!(
            questions[2].words(),
            "Another session is working here. Start anyway, or wait?"
        );
        assert_eq!(
            questions[1].left_out().as_deref(),
            Some("2 files that look private, such as .env, are left out of sessions' copies."),
            "what is left out is said before the yes"
        );
        assert!(questions.iter().all(|question| question.note().is_some()));
        assert_eq!(questions[0].left_out(), None);
        assert_eq!(questions[2].left_out(), None);
        // Only the starting-point question can save anything.
        assert!(questions[2..].iter().all(|question| {
            question
                .answers()
                .iter()
                .all(|(a, _)| *a != StartAnswer::Save)
        }));
    }

    #[test]
    fn a_file_with_a_password_is_left_out_until_the_person_ticks_it() {
        let found = ["config.js".to_owned(), "notes/keys.txt".to_owned()];
        let mut question = StartQuestion::about_starting_point(12, false, 0, &found, None);
        assert!(question.words().contains("(12 files)"));
        assert!(question.secret_note().is_some());
        assert_eq!(question.agreed().left_out, found);
        assert_eq!(question.agreed().included, Vec::<String>::new());

        question.include(0, true);
        question.include(9, true);
        assert!(
            question.words().contains("(13 files)"),
            "counted once ticked"
        );
        let agreed = question.agreed();
        assert_eq!(agreed.included, ["config.js"]);
        assert_eq!(agreed.left_out, ["notes/keys.txt"]);
        assert!(agreed.covers(&found));
        assert!(!agreed.covers(&["new.js".to_owned()]));
        assert_eq!(agreed.not_included(found.to_vec()), ["notes/keys.txt"]);

        // Asked once more, with one file more: the tick is kept and it says why.
        let more = [found[0].clone(), found[1].clone(), "new.js".to_owned()];
        let again = StartQuestion::about_starting_point(12, false, 0, &more, Some(&agreed));
        assert_eq!(again.agreed().included, ["config.js"]);
        assert_eq!(again.agreed().left_out, ["notes/keys.txt", "new.js"]);
        assert_eq!(again.note().as_deref(), Some(secret_files::ASKED_AGAIN));
        assert_eq!(
            StartQuestion::Busy { reason: None }.agreed(),
            Agreed::default()
        );
    }

    #[test]
    fn a_busy_folder_gives_a_copy_unless_it_cannot() {
        assert!(copy_by_default(true, false));
        assert!(!copy_by_default(true, true));
        assert!(!copy_by_default(false, false));
    }
}

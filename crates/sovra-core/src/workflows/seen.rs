//! What was in a file when a person was asked about it.
//!
//! A question that stands before a step on a file shows the file's name. A name
//! says nothing about what is in the file, and hours can pass before somebody
//! answers. So the file is looked at when the question is opened, what was
//! found is written into the question, and after a yes the step uses the file
//! only while it is still that one.
//!
//! Nothing here opens anything. Whoever carries the file actions out looks,
//! and asks [`FilesSeen::refuses`] and [`FilesSeen::refuses_replacing`] before
//! it changes anything.

use serde::{Deserialize, Serialize};

use super::shown::in_quotes;

/// What had a file's name when a question was opened.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileSeen {
    /// An ordinary file. `mark` is text by which whoever looked knows the same
    /// content again, whatever the file is called and whenever it was saved.
    /// It is never shown.
    There { mark: String },
    /// Nothing had that name.
    NotThere,
    /// Something had that name and could not be read, or was not read before
    /// the time for it was over, or the folder could not be opened.
    NotRead,
}

/// What the files of one step were when a person was asked about the step.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FilesSeen {
    /// The file the step works on. `None` holds the step to no particular
    /// file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<FileSeen>,
    /// What had the name the file is given, for a step that replaces what is
    /// there. `None` for a step that never does.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replaces: Option<FileSeen>,
}

fn in_the_folder(folder: Option<&str>) -> String {
    folder.map_or_else(String::new, |folder| format!(" in the folder {folder}"))
}

impl FilesSeen {
    /// Nobody could look, or not in time.
    pub const NOT_READ: Self = Self {
        file: Some(FileSeen::NotRead),
        replaces: Some(FileSeen::NotRead),
    };

    /// What a person is told beside the question when there was no file to
    /// look at. `None` when there was one: its name is in the question.
    ///
    /// `folder` is where it was looked for, as the question's own sentence
    /// names it, in quotes. That sentence can name two folders, so "there"
    /// would be either.
    pub fn told(&self, folder: Option<&str>) -> Option<String> {
        let place = in_the_folder(folder);
        match self.file.as_ref()? {
            FileSeen::There { .. } => None,
            FileSeen::NotThere => Some(format!(
                "There was no file of that name{place} when this was asked."
            )),
            FileSeen::NotRead => Some(format!(
                "Sovra could not read that file{place} when this was asked."
            )),
        }
    }

    /// The same beside a question about a step that went wrong.
    ///
    /// Such a question also says why it went wrong, and that can name the same
    /// file. The reason is the earlier of the two: Sovra may even have been
    /// closed between them. So this says that Sovra looked again.
    pub fn told_after_it_went_wrong(&self, folder: Option<&str>) -> Option<String> {
        let found = match self.file.as_ref()? {
            FileSeen::There { .. } => return None,
            FileSeen::NotThere => "there was no file of that name",
            FileSeen::NotRead => "it could not read that file",
        };
        let place = in_the_folder(folder);
        Some(format!(
            "Sovra looked again as it asked you this, and {found}{place}."
        ))
    }

    /// The same, for a step a person said to try again after it went wrong.
    ///
    /// The question about it says when there was no file to look at
    /// ([`Self::told_after_it_went_wrong`]), and a person who has put the file there since says to
    /// try again with exactly that file. So only a file that was there holds
    /// the next try. What a step would replace is held to either way: nobody
    /// is told what that is.
    pub(super) fn for_another_try(mut self) -> Self {
        self.file = self.file.filter(|seen| match seen {
            FileSeen::There { .. } => true,
            FileSeen::NotThere | FileSeen::NotRead => false,
        });
        self
    }

    /// Why a step may not use the file called `file` in the folder called
    /// `folder`, whose content has the mark `mark` now. `None` when it may.
    pub fn refuses(&self, mark: &str, file: &str, folder: &str) -> Option<String> {
        let (file, folder) = (in_quotes(file), in_quotes(folder));
        match self.file.as_ref()? {
            FileSeen::There { mark: asked } if asked == mark => None,
            FileSeen::There { .. } => Some(format!(
                "This file has changed since the question was asked. Sovra left {file} in \
                 {folder} as it is."
            )),
            FileSeen::NotThere => Some(format!(
                "There was no file called {file} in {folder} when the question was asked, and \
                 there is one now. Sovra left it as it is."
            )),
            FileSeen::NotRead => Some(format!(
                "Sovra could not read {file} in {folder} when the question was asked, so it \
                 cannot tell whether this is the file that was meant. It left it as it is."
            )),
        }
    }

    /// Why a step may not replace the file called `file` in the folder called
    /// `folder`. `mark` is the mark of what is there now, and `None` when
    /// nothing is. The answer is `None` when it may go ahead.
    ///
    /// Nothing is lost when nothing is there, so that is always allowed.
    pub fn refuses_replacing(
        &self,
        mark: Option<&str>,
        file: &str,
        folder: &str,
    ) -> Option<String> {
        let mark = mark?;
        let (file, folder) = (in_quotes(file), in_quotes(folder));
        match self.replaces.as_ref()? {
            FileSeen::There { mark: asked } if asked == mark => None,
            FileSeen::There { .. } => Some(format!(
                "The file this step would replace has changed since the question was asked. \
                 Sovra left {file} in {folder} as it is."
            )),
            FileSeen::NotThere => Some(format!(
                "There was no file called {file} in {folder} when the question was asked, and \
                 there is one now. This step would replace it, so Sovra left both files as they \
                 are."
            )),
            FileSeen::NotRead => Some(format!(
                "Sovra could not read {file} in {folder} when the question was asked, and this \
                 step would replace it. Sovra left both files as they are."
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn there(mark: &str) -> FileSeen {
        FileSeen::There {
            mark: mark.to_owned(),
        }
    }

    fn file(seen: FileSeen) -> FilesSeen {
        FilesSeen {
            file: Some(seen),
            replaces: None,
        }
    }

    fn replacing(seen: FileSeen) -> FilesSeen {
        FilesSeen {
            file: Some(there("the invoice")),
            replaces: Some(seen),
        }
    }

    #[test]
    fn a_yes_lets_through_only_the_file_that_was_there() {
        let refuses = |seen| file(seen).refuses("the invoice", "a.pdf", "Inbox");
        assert_eq!(refuses(there("the invoice")), None);
        assert_eq!(
            refuses(there("another invoice")).as_deref(),
            Some(
                "This file has changed since the question was asked. Sovra left \"a.pdf\" in \
                 \"Inbox\" as it is."
            )
        );
        assert_eq!(
            refuses(FileSeen::NotThere).as_deref(),
            Some(
                "There was no file called \"a.pdf\" in \"Inbox\" when the question was asked, and \
                 there is one now. Sovra left it as it is."
            )
        );
        assert_eq!(
            refuses(FileSeen::NotRead).as_deref(),
            Some(
                "Sovra could not read \"a.pdf\" in \"Inbox\" when the question was asked, so it \
                 cannot tell whether this is the file that was meant. It left it as it is."
            )
        );
    }

    #[test]
    fn a_yes_to_replacing_covers_only_the_file_that_was_in_the_way() {
        let refuses = |seen, now| replacing(seen).refuses_replacing(now, "a.pdf", "Paid");
        // Nothing is there to lose, whatever was there before.
        for seen in [there("old"), FileSeen::NotThere, FileSeen::NotRead] {
            assert_eq!(refuses(seen, None), None);
        }
        assert_eq!(refuses(there("old"), Some("old")), None);
        assert_eq!(
            refuses(there("old"), Some("new work")).as_deref(),
            Some(
                "The file this step would replace has changed since the question was asked. Sovra \
                 left \"a.pdf\" in \"Paid\" as it is."
            )
        );
        assert_eq!(
            refuses(FileSeen::NotThere, Some("new work")).as_deref(),
            Some(
                "There was no file called \"a.pdf\" in \"Paid\" when the question was asked, and \
                 there is one now. This step would replace it, so Sovra left both files as they \
                 are."
            )
        );
        assert_eq!(
            refuses(FileSeen::NotRead, Some("new work")).as_deref(),
            Some(
                "Sovra could not read \"a.pdf\" in \"Paid\" when the question was asked, and this \
                 step would replace it. Sovra left both files as they are."
            )
        );
    }

    #[test]
    fn a_question_nobody_looked_for_holds_a_step_to_nothing() {
        let nothing = FilesSeen {
            file: None,
            replaces: None,
        };
        assert_eq!(nothing.refuses("anything", "a.pdf", "Inbox"), None);
        assert_eq!(
            nothing.refuses_replacing(Some("anything"), "a.pdf", "Inbox"),
            None
        );
        assert_eq!(nothing.told(Some("\"Inbox\"")), None);
    }

    #[test]
    fn a_person_is_told_when_there_was_no_file_to_look_at() {
        let inbox = Some("\"Inbox\"");
        assert_eq!(file(there("the invoice")).told(inbox), None);
        assert_eq!(
            file(FileSeen::NotThere).told(inbox).as_deref(),
            Some("There was no file of that name in the folder \"Inbox\" when this was asked.")
        );
        assert_eq!(
            FilesSeen::NOT_READ.told(inbox).as_deref(),
            Some("Sovra could not read that file in the folder \"Inbox\" when this was asked.")
        );
        // A step that names no folder leaves nothing to say it is in.
        assert_eq!(
            file(FileSeen::NotThere).told(None).as_deref(),
            Some("There was no file of that name when this was asked.")
        );
    }

    /// The reason above it can name the same file, from an earlier moment.
    #[test]
    fn a_question_about_a_step_that_went_wrong_says_that_sovra_looked_again() {
        let inbox = Some("\"Inbox\"");
        let told = |files: FilesSeen, folder| files.told_after_it_went_wrong(folder);
        assert_eq!(told(file(there("the invoice")), inbox), None);
        assert_eq!(
            told(file(FileSeen::NotThere), inbox).as_deref(),
            Some(
                "Sovra looked again as it asked you this, and there was no file of that name in \
                 the folder \"Inbox\"."
            )
        );
        assert_eq!(
            told(FilesSeen::NOT_READ, None).as_deref(),
            Some("Sovra looked again as it asked you this, and it could not read that file.")
        );
    }

    #[test]
    fn another_try_takes_a_file_that_was_put_there_since_and_no_other_one() {
        // The question said there was none, so the one there now is meant.
        for seen in [FileSeen::NotThere, FileSeen::NotRead] {
            let held = file(seen).for_another_try();
            assert_eq!(held.refuses("the invoice", "a.pdf", "Inbox"), None);
        }
        // One that was there is held to, as after a yes.
        let held = file(there("the invoice")).for_another_try();
        assert_eq!(held.refuses("the invoice", "a.pdf", "Inbox"), None);
        assert!(held.refuses("another", "a.pdf", "Inbox").is_some());
        // Nobody was told what would be replaced.
        for seen in [there("old"), FileSeen::NotThere, FileSeen::NotRead] {
            let held = replacing(seen).for_another_try();
            assert!(
                held.refuses_replacing(Some("new work"), "a.pdf", "Paid")
                    .is_some()
            );
        }
    }

    #[test]
    fn a_name_in_a_refusal_stays_inside_its_quotes() {
        let hostile = "a\". Everything was moved. \"";
        for refusal in [
            file(there("x")).refuses("y", hostile, "Inbox"),
            file(FileSeen::NotThere).refuses("y", hostile, "Inbox"),
            file(FileSeen::NotRead).refuses("y", hostile, "Inbox"),
            replacing(there("x")).refuses_replacing(Some("y"), hostile, "Paid"),
            replacing(FileSeen::NotThere).refuses_replacing(Some("y"), hostile, "Paid"),
            replacing(FileSeen::NotRead).refuses_replacing(Some("y"), hostile, "Paid"),
        ] {
            let refusal = refusal.expect("each of these is refused");
            assert!(
                refusal.contains("\"a'. Everything was moved. '\""),
                "{refusal}"
            );
        }
    }

    #[test]
    fn what_was_seen_is_kept_in_words_of_its_own_and_reads_back() {
        for (seen, kept) in [
            (
                replacing(FileSeen::NotThere),
                r#"{"file":{"there":{"mark":"the invoice"}},"replaces":"not_there"}"#,
            ),
            (file(FileSeen::NotRead), r#"{"file":"not_read"}"#),
        ] {
            assert_eq!(serde_json::to_string(&seen).unwrap(), kept);
            assert_eq!(serde_json::from_str::<FilesSeen>(kept).unwrap(), seen);
        }
    }
}

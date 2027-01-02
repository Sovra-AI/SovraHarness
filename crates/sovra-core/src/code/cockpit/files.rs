//! The rail beside the card: the files a session edited and whether its changes
//! are saved.
//!
//! Everything here is a fact Sovra already has: the files the board saw change,
//! the counts of the step that waits, and git's last report. No reason is written
//! by a model.

use std::collections::BTreeSet;

use super::bands::PROJECT_FOLDER;
use crate::code::SessionGit;
use crate::code::board::{AgentAsk, AgentCard, claim_path};

/// Why a file the waiting step would change is marked.
pub const STEP_CHANGES_IT: &str = "This step changes it";
/// Why a file the waiting command names is marked.
pub const COMMAND_NAMES_IT: &str = "The command names it";

/// Said until Sovra has looked whether the session's changes are saved.
pub const CHECKING: &str = "Checking whether its changes are saved…";
/// Said for a folder whose changes cannot be saved. The same words as the
/// Sessions list uses, and no name of a tool.
pub const NO_CHECKPOINTS: &str =
    "This folder doesn't keep checkpoints, so there is nothing to save here.";

/// Said under a finished session whose changes clash, where **Save changes**
/// cannot be pressed.
pub const CLASHING: &str = "Some files have clashing changes, so they cannot be saved yet. Open the full conversation, under More, and settle them there first.";

/// Whether **Save changes** can be pressed now, and why not when it cannot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Save {
    /// There are changes, and nothing stands in the way of saving them.
    Ready,
    /// Every change is saved.
    Nothing,
    /// Changes clash: they are settled before anything is saved.
    Clashing,
    /// Sovra has not looked yet.
    Checking,
    /// The folder keeps no checkpoints.
    NoCheckpoints,
}

impl Save {
    /// Why the button cannot be pressed, for the button itself to say. `None`
    /// when it can.
    #[must_use]
    pub fn why_not(self) -> Option<&'static str> {
        match self {
            Self::Ready => None,
            Self::Nothing => Some("There is nothing to save: every change is saved."),
            Self::Clashing => Some(CLASHING),
            Self::Checking => Some("Sovra is still checking whether there is anything to save."),
            Self::NoCheckpoints => Some(NO_CHECKPOINTS),
        }
    }

    /// What the card says under its first line, where that line does not
    /// already say why: unsaved work beside a button that cannot be pressed
    /// needs its reason in sight.
    #[must_use]
    pub fn caption(self) -> Option<&'static str> {
        match self {
            Self::Clashing => Some(CLASHING),
            Self::Ready | Self::Nothing | Self::Checking | Self::NoCheckpoints => None,
        }
    }
}

/// Whether the session's changes can be saved now, from git's last report.
#[must_use]
pub fn save(git: Option<&SessionGit>) -> Save {
    let Some(git) = git.filter(|git| git.checked) else {
        return Save::Checking;
    };
    match &git.status {
        None => Save::NoCheckpoints,
        Some(status) if !status.dirty() => Save::Nothing,
        Some(status) if status.conflicted() => Save::Clashing,
        Some(_) => Save::Ready,
    }
}

/// What went wrong with the session's changes last, with the way on: a save
/// that failed is said on the card, never left as "Not saved yet" alone.
#[must_use]
pub fn trouble(git: Option<&SessionGit>) -> Option<String> {
    let error = git?
        .error
        .as_deref()
        .map(str::trim)
        .filter(|e| !e.is_empty())?;
    let stop = if error.ends_with(['.', '!', '?', '…']) {
        ""
    } else {
        "."
    };
    let on = match save(git) {
        Save::Ready => "Nothing is lost, and the message is kept: press Save changes to try again.",
        Save::Nothing | Save::Clashing | Save::Checking | Save::NoCheckpoints => {
            "Nothing is lost. Open the full conversation, under More, to look into it."
        }
    };
    Some(format!("That did not work: {error}{stop} {on}"))
}

/// Said under **Files edited** for a session that changed nothing, in a folder
/// with no change of anyone's ([`files_part`]).
pub const NO_FILES: &str = "Nothing changed yet.";
/// Said beside **Files edited** in place of a count, for the same session.
pub const NONE: &str = "none";

/// What stands beside the **Files edited** heading: how many files, or "none".
/// Lines added and removed are not summed here: Sovra counts them only for the
/// step that waits, and a sum of those alone would say too little.
#[must_use]
pub fn files_count(files: usize) -> String {
    match files {
        0 => NONE.to_owned(),
        files => files.to_string(),
    }
}

/// What the rail shows under **Files edited**.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FilesPart {
    /// The files the session edited, as a list.
    List,
    /// [`NO_FILES`]: it edited nothing and its folder has no change either.
    Nothing,
    /// Nothing at all, not even the heading: **Changes** speaks alone.
    Hidden,
}

/// What **Files edited** shows, so it and **Changes** are true together. The
/// two read different things: `files` is how many files the session changed
/// through its own edit steps (what the board saw), `save` is the folder's own
/// state from git's last report ([`save`]). A command the session ran can
/// change a file without an edit step, and so can anyone else at work in the
/// folder; Sovra cannot tell which it was. So with no file of its own and
/// changes in the folder, "Nothing changed yet" would be untrue and is not
/// said: the part is left out and **Changes** says what is there.
#[must_use]
pub fn files_part(files: usize, save: Save) -> FilesPart {
    if files > 0 {
        return FilesPart::List;
    }
    match save {
        Save::Ready | Save::Clashing => FilesPart::Hidden,
        Save::Nothing | Save::Checking | Save::NoCheckpoints => FilesPart::Nothing,
    }
}

/// The rail as one line, where it has no room beside the card: "Files edited 6
/// · Not saved yet: 6 files changed", "No files edited · All changes saved",
/// and the line about the changes alone where **Files edited** is left out
/// ([`files_part`]). `line` is [`changes_line`].
#[must_use]
pub fn rail_line(files: usize, save: Save, line: &str) -> String {
    match files_part(files, save) {
        FilesPart::List => format!("Files edited {files} · {line}"),
        FilesPart::Nothing => format!("No files edited · {line}"),
        FilesPart::Hidden => line.to_owned(),
    }
}

/// Said for a session that finished in its own copy with work the project
/// does not have. One sentence for the fact, wherever it is said: the Sessions
/// page says it under the session, the Cockpit under **Changes**.
pub const COPY_WAITS: &str =
    "This session worked in its own copy. The project itself has not changed yet.";
/// Said under **Changes** while a session is still at work in its own copy.
pub const COPY_AT_WORK: &str = "It works in its own copy. The project itself has not changed yet.";
/// Said there for an own copy with nothing waiting to go into the project.
pub const COPY_IN: &str =
    "It works in its own copy. Nothing in it is waiting to go into the project.";

/// Where the work of `card`'s session is, when it has a copy of its own: the
/// changes beside it are not the project's until they are brought in.
#[must_use]
pub fn copy_line(card: &AgentCard) -> Option<&'static str> {
    if !card.own_copy {
        return None;
    }
    // The board's own rule for work that can be brought in now, so this line
    // and **Bring into project** never disagree.
    Some(if card.waits_to_be_brought_in() {
        COPY_WAITS
    } else if card.to_bring_in {
        COPY_AT_WORK
    } else {
        COPY_IN
    })
}

/// "and 12 more", under a list that was capped.
#[must_use]
pub fn more_words(more: usize) -> Option<String> {
    (more > 0).then(|| format!("and {more} more"))
}

/// One file in **Files edited**.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditedFile {
    /// Relative to the session's folder where it lies inside it.
    pub path: String,
    /// Lines added and removed, only where Sovra counted them.
    pub added: Option<usize>,
    pub removed: Option<usize>,
    /// The request that waits is about this file.
    pub pending: bool,
    /// Why it is marked, as a fact.
    pub why: Option<&'static str>,
}

impl EditedFile {
    /// The path as its folders, with the separator that ends them, and the
    /// file's own name: the name is what is read, the folders say where.
    #[must_use]
    pub fn parts(&self) -> (&str, &str) {
        let cut = self.path.rfind(['/', '\\']).map_or(0, |at| at + 1);
        self.path.split_at(cut)
    }

    /// "+12 −3", only where Sovra counted the lines.
    #[must_use]
    pub fn counts(&self) -> Option<String> {
        let (added, removed) = (self.added?, self.removed?);
        Some(format!("+{added} −{removed}"))
    }

    /// The row as one sentence, for a screen reader.
    #[must_use]
    pub fn says(&self) -> String {
        let mut says = self.path.clone();
        if let (Some(added), Some(removed)) = (self.added, self.removed) {
            says = format!("{says}: {added} added, {removed} removed");
        }
        if let Some(why) = self.why {
            says.push_str(". ");
            says.push_str(why);
        }
        says
    }
}

/// The files `card`'s session edited, at most `limit` of them, and how many more
/// there are. What the waiting request `ask` is about comes first: the files the
/// step would change, with their counts, then the files its command names. The
/// rest follow in path order, so a capped list never hides the file being decided.
#[must_use]
pub fn edited(card: &AgentCard, ask: Option<&AgentAsk>, limit: usize) -> (Vec<EditedFile>, usize) {
    let mut listed = BTreeSet::new();
    let mut files = Vec::new();
    let (changes, request) = match ask {
        Some(AgentAsk::Step { changes, .. }) => (changes.as_slice(), ask.map(AgentAsk::whole)),
        Some(AgentAsk::Question { .. }) | None => (&[][..], None),
    };
    for change in changes {
        // The board keeps a session's files as it compares them between sessions.
        let path = claim_path(&card.folder, &change.path);
        if listed.insert(path.clone()) {
            files.push(EditedFile {
                path,
                added: Some(change.added),
                removed: Some(change.removed),
                pending: true,
                why: Some(STEP_CHANGES_IT),
            });
        }
    }
    let (named, other): (Vec<_>, Vec<_>) = card
        .files
        .iter()
        .filter(|path| !listed.contains(*path))
        .partition(|path| request.as_deref().is_some_and(|text| touches(text, path)));
    files.extend(named.into_iter().map(|path| EditedFile {
        path: path.clone(),
        added: None,
        removed: None,
        pending: true,
        why: Some(COMMAND_NAMES_IT),
    }));
    files.extend(other.into_iter().map(|path| EditedFile {
        path: path.clone(),
        added: None,
        removed: None,
        pending: false,
        why: None,
    }));
    let more = files.len().saturating_sub(limit);
    files.truncate(limit);
    (files, more)
}

/// Whether `request` names the file at `path`: the path itself, or its file name,
/// as a whole word. `npm test -- cart.test.ts` names `src/cart.test.ts` and not
/// `src/old-cart.test.ts`.
#[must_use]
pub fn touches(request: &str, path: &str) -> bool {
    let path = path.trim();
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    names(request, path, false) || (name != path && names(request, name, true))
}

/// Whether `word` stands in `text` with nothing of a longer name around it.
/// `after_folder` lets a file name follow a folder's separator.
fn names(text: &str, word: &str, after_folder: bool) -> bool {
    if word.is_empty() {
        return false;
    }
    let in_name = |character: char| character.is_alphanumeric() || matches!(character, '_' | '-');
    text.match_indices(word).any(|(start, found)| {
        let before = text[..start].chars().next_back();
        let mut after = text[start + found.len()..].chars();
        let starts = before.is_none_or(|character| {
            let separator = matches!(character, '/' | '\\');
            !(in_name(character) || character == '.' || (separator && !after_folder))
        });
        let ends = match after.next() {
            None => true,
            // A full stop ends a sentence, or goes on into a longer name.
            Some('.') => !after.next().is_some_and(in_name),
            Some(character) => !(in_name(character) || matches!(character, '/' | '\\')),
        };
        starts && ends
    })
}

/// Whether the session's changes are saved, in one line, from git's last report.
#[must_use]
pub fn changes_line(git: Option<&SessionGit>) -> String {
    let Some(git) = git.filter(|git| git.checked) else {
        return CHECKING.to_owned();
    };
    let Some(status) = &git.status else {
        return NO_CHECKPOINTS.to_owned();
    };
    if status.dirty() {
        let files = status.files.len();
        return format!(
            "{NOT_SAVED}: {files}{} file{} changed",
            if status.truncated { " or more" } else { "" },
            if files == 1 && !status.truncated {
                ""
            } else {
                "s"
            },
        );
    }
    match git.last_commit.as_deref().map(str::trim) {
        Some(commit) if !commit.is_empty() => {
            format!("All changes saved · last save {}", short_save(commit))
        }
        Some(_) | None => "All changes saved".to_owned(),
    }
}

/// What **Changes** says in the rail, or `None` when there is nothing to say: a
/// session that changed no file, in a folder where every change is saved. `line`
/// is [`changes_line`], `save` is [`save`], `place` is the folder the session
/// works in by name and `files` is how many files it edited. Changes that are not
/// saved are said with where they are: "Not saved yet: 4 files changed in
/// checkout-validation."
#[must_use]
pub fn changes_note(line: &str, save: Save, place: &str, files: usize) -> Option<String> {
    match save {
        Save::Nothing if files == 0 => None,
        Save::Ready | Save::Clashing => {
            let place = if place == PROJECT_FOLDER {
                "the project folder"
            } else {
                place
            };
            Some(format!("{line} in {place}."))
        }
        Save::Nothing | Save::Checking | Save::NoCheckpoints => Some(line.to_owned()),
    }
}

/// How a line about unsaved changes starts. A card that shows the line leaves
/// its own count of changed files out: the line already gives one.
pub const NOT_SAVED: &str = "Not saved yet";

/// As many characters of a save's long name as git itself shows.
const SAVE_NAME: usize = 7;

/// `commit` as a person can read it: git's long name for a save, forty letters
/// and digits, is cut to the short one git shows everywhere else. Words after
/// it (what the save was called) are kept.
fn short_save(commit: &str) -> String {
    let (name, rest) = commit
        .split_once(char::is_whitespace)
        .map_or((commit, ""), |(name, rest)| (name, rest.trim()));
    let long = name.len() > SAVE_NAME && name.chars().all(|c| c.is_ascii_hexdigit());
    let name = if long { &name[..SAVE_NAME] } else { name };
    if rest.is_empty() {
        name.to_owned()
    } else {
        format!("{name} {rest}")
    }
}

#[cfg(test)]
#[path = "files_tests.rs"]
mod tests;

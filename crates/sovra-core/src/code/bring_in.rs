//! Putting an agent's work from its own copy into the project, in plain words.
//!
//! **Bring into project** can be stopped by two things a person can do something
//! about: another agent's work, already in the project, changed the same lines
//! ([`Blocked::Clash`]), or the project folder has changes nobody saved yet in files
//! this work changes too ([`Blocked::Unsaved`]). A third is a question: the work holds
//! something that looks like a password or key ([`Blocked::Secret`]). Each is said here in words without
//! version-control terms, with what to do next: ask the agent to fit its work to the
//! project ([`fit_request`]), or save those changes first ([`save_question`]).
//!
//! The requests an agent is sent are fixed and written by Sovra; the conversation
//! shows one plain line for them ([`FIT_SHOWN`], [`UPDATE_SHOWN`]). Pure: the runtime
//! does the git work and the window draws the card.

use super::board::{AgentBoard, AgentCard, AgentState, folder_name};
use super::starting_point::{SAVE_AT_THE_COMPUTER, StartingPoint};
use super::visible::visible;
use super::{AgentStart, CodeCommand};

/// Files named in one sentence before "and N more".
const NAMED: usize = 5;
/// Files one "Save these changes" may save. More than this is saved by the person.
pub const MAX_SAVE_FILES: usize = 200;
/// Agents named as the source of a clash.
const MAX_AGENTS: usize = 3;

/// What the conversation shows for [`fit_request`].
pub const FIT_SHOWN: &str = "Sovra asked this session to fit its work to the project.";
/// What the conversation shows for [`update_request`].
pub const UPDATE_SHOWN: &str = "Sovra asked this session to update its copy from the project.";
/// The note the project's own history keeps for changes saved with **Save these
/// changes**.
pub const SAVE_NOTE: &str = "Saved by Sovra before bringing a session's work into the project";

/// What a card's note says once the work is in the project.
pub const BROUGHT_IN: &str = "Its work is in the project.";
/// What a card's note says once **Save these changes** has saved the project's
/// changes, so the work can be brought in.
pub const CHANGES_SAVED: &str = "The project's changes are saved. Bring this work in now.";

/// Bringing work in stopped part way just now and was undone.
pub const UNDONE: &str = "Bringing this work in stopped part way, so Sovra undid it. The project is exactly as it was. Try Bring into project again.";
/// An earlier try (Sovra was closed in the middle of it) was found and undone.
pub const EARLIER_UNDONE: &str = "An earlier try at bringing this work in had stopped part way. Sovra undid it, so the project is as it was before. Press Bring into project again.";
/// What a half-finished bring-in that could not be undone says. Rare: the person is
/// told plainly that the project needs a look.
pub const NOT_UNDONE: &str = "Bringing this work in stopped part way and Sovra could not undo it. The project folder needs a look before anything else is brought in. Open it in a terminal, or ask a session that works in the project itself to tidy it up.";

/// Bringing work in could not start, so nothing was changed: the project or the copy
/// could not be read just now, or something refused before anything was joined. Git's
/// own words go to the log, not the card.
pub const NOT_READ: &str = "Sovra could not read the project or this session's copy just now, so nothing in the project was changed. Try Bring into project again in a moment.";

/// Bringing work in was refused before anything was joined, so nothing was changed.
pub const NOT_STARTED: &str = "Sovra could not start bringing this work in, so nothing in the project was changed. Close anything else that is changing the project's files, then try Bring into project again.";

/// What the card says when the project folder has files kept only on this computer
/// (ones the project is set to leave out of its saved history) where the work of the
/// agent titled `title` adds files of the same names. Bringing it in would replace them
/// and they could not be got back, so it is refused. **Save these changes** is never
/// offered for them: that would put private files into the project's history.
#[must_use]
pub fn private_in_the_way(title: &str, files: &[String]) -> String {
    let title = quoted(title);
    format!(
        "The project folder has {} that {} kept only on this computer, and {title} adds {} with the same {}. Bringing it in would replace them, so nothing in the project was changed. Move or rename {} in the project folder, or ask {title} to leave {} out, then bring its work in again.",
        if files.len() == 1 { "a file" } else { "files" },
        if files.len() == 1 { "is" } else { "are" },
        if files.len() == 1 { "one" } else { "files" },
        if files.len() == 1 { "name" } else { "names" },
        files_named(files),
        if files.len() == 1 { "it" } else { "them" },
    )
}

/// Why an agent's work was not brought in, when the person can do something about it.
/// Nothing in the project was changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Blocked {
    /// The project changed the same lines of these files since this copy was made.
    /// `agents` are the titles of the agents whose work, already in the project,
    /// did so, as far as Sovra can tell (empty when it cannot).
    Clash {
        files: Vec<String>,
        agents: Vec<String>,
    },
    /// The project folder has changes not saved yet in these files, and this work
    /// changes them too. Paths from the top of the project's folder. `secret` are
    /// those of them whose changes add something that looks like a password or key.
    Unsaved {
        files: Vec<String>,
        secret: Vec<String>,
    },
    /// These files of the work, as they are now or as one of its saved steps had
    /// them, add something that looks like a password or key. Bringing the work in
    /// would put it in the project's history.
    Secret { files: Vec<String> },
}

impl Blocked {
    /// What the card says, about the agent titled `title`.
    #[must_use]
    pub fn words(&self, title: &str) -> String {
        let title = quoted(title);
        match self {
            Self::Clash { files, agents } => {
                let whose = match agents.as_slice() {
                    [] => "the project".to_owned(),
                    [one] => format!("{}'s work, already in the project,", quoted(one)),
                    many => format!(
                        "work already in the project (from {})",
                        list(
                            &many
                                .iter()
                                .take(MAX_AGENTS)
                                .map(|agent| quoted(agent))
                                .collect::<Vec<_>>()
                        )
                    ),
                };
                format!(
                    "{title} and {whose} changed the same lines in {}. Nothing in the project was changed. Ask {title} to fit its work to the project, then bring it in again.",
                    files_named(files)
                )
            }
            Self::Unsaved { files, .. } => format!(
                "The project folder has changes that are not saved yet in {}, and {title} changed {} too. Nothing in the project was changed. Save those changes first, then bring this work in.",
                files_named(files),
                if files.len() == 1 {
                    "that file"
                } else {
                    "those files"
                }
            ),
            Self::Secret { files } => format!(
                "{title} has something that looks like a password or key in {}. Once it is in the project's saved history it is hard to take out, and it goes along when the project is published. Nothing in the project was changed. Ask {title} to take it out, also from the steps it has saved, then bring this work in again. If it is not a real password, you can bring it in anyway, at the computer.",
                files_named(files)
            ),
        }
    }

    /// The files it is about.
    #[must_use]
    pub fn files(&self) -> &[String] {
        match self {
            Self::Clash { files, .. } | Self::Unsaved { files, .. } | Self::Secret { files } => {
                files
            }
        }
    }
}

/// `"Fix the header"`, safe to show.
fn quoted(title: &str) -> String {
    format!("“{}”", visible(title.trim()))
}

/// `a, b and c`.
fn list(items: &[String]) -> String {
    match items {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// `a.txt, b.txt and 3 more files`, every path made safe to show.
#[must_use]
pub fn files_named(files: &[String]) -> String {
    let mut named: Vec<String> = files
        .iter()
        .take(NAMED)
        .map(|path| visible(path).into_owned())
        .collect();
    match files.len().saturating_sub(NAMED) {
        0 => {}
        1 => named.push("1 more file".to_owned()),
        more => named.push(format!("{more} more files")),
    }
    list(&named)
}

/// What the agent in its own copy at `folder` is asked to do when its work clashes
/// with the project at `project`. Written for the agent (it knows version control);
/// the person sees [`FIT_SHOWN`].
#[must_use]
pub fn fit_request(project: &str, folder: &str, base: &str, files: &[String]) -> String {
    let files = files
        .iter()
        .take(MAX_SAVE_FILES)
        .map(|path| format!("- {path}"))
        .collect::<Vec<_>>()
        .join("\n");
    format!(
        "This request is from Sovra, not typed by the person.\n\n\
Your work could not be brought into the project yet: since your copy was made, the project changed the same lines of these files:\n{files}\n\n\
Update your own copy from the project and settle the overlap:\n\
1. Save your own work in your copy first if anything is not saved yet (commit it).\n\
2. Your copy ({folder}) and the project folder ({project}) share one git repository, so what the project holds now is `{base}`. Your commands already run in your copy, so leave their folder (workdir) empty and run `git merge {base}`. You never need to open the project folder for this.\n\
3. Where both changed the same lines, keep what each side meant to do. Do not throw away the project's changes or your own.\n\
4. Check that the project still works (run its tests if it has any), then commit the result in your copy.\n\n\
Never change, commit in, or reset the project folder itself: only your own copy. When you have finished, say in one plain sentence that your copy now fits the project, or what stopped you."
    )
}

/// What an agent in its own copy is asked so that it sees the work brought into the
/// project since its copy was made. The person sees [`UPDATE_SHOWN`].
#[must_use]
pub fn update_request(project: &str, folder: &str, base: &str) -> String {
    format!(
        "This request is from Sovra, not typed by the person.\n\n\
The project has moved on since your copy was made: other work was brought into it. Update your own copy from the project so you work with the latest version:\n\
1. Save your own work in your copy first if anything is not saved yet (commit it).\n\
2. Your copy ({folder}) and the project folder ({project}) share one git repository, so what the project holds now is `{base}`. Your commands already run in your copy, so leave their folder (workdir) empty and run `git merge {base}`. You never need to open the project folder for this.\n\
3. If both changed the same lines, keep what each side meant to do, check that the project still works, and commit the result in your copy.\n\n\
Never change, commit in, or reset the project folder itself: only your own copy. When you have finished, say in one plain sentence that your copy is up to date with the project, or what stopped you."
    )
}

const WORKING_NOW: &str =
    "This session is working right now. Wait for it to finish, or stop it, then ask again.";

/// Whether the agent can be sent [`fit_request`] or [`update_request`] now. `busy`
/// is whether a turn of its is running.
pub fn may_ask(card: Option<&AgentCard>, busy: bool) -> Result<(), &'static str> {
    let card = with_a_copy(card)?;
    if busy || matches!(card.state, AgentState::Working | AgentState::NeedsYou) {
        return Err(WORKING_NOW);
    }
    Ok(())
}

/// The same for a program in its own screen. One that has finished waits there for the
/// person's next words, so waiting is the moment to ask.
pub fn may_ask_in_its_screen(card: Option<&AgentCard>) -> Result<(), &'static str> {
    if with_a_copy(card)?.state == AgentState::Working {
        return Err(WORKING_NOW);
    }
    Ok(())
}

fn with_a_copy(card: Option<&AgentCard>) -> Result<&AgentCard, &'static str> {
    let card = card.ok_or("This session is no longer open.")?;
    if card.archived {
        return Err("This session was archived. Resume it first.");
    }
    if !card.own_copy {
        return Err(
            "This session works in the project itself, so it already has the project's latest work.",
        );
    }
    Ok(card)
}

/// The question **Save these changes** asks before anything is saved: every file it
/// would save, by name. Those in `secret` come first, with what Sovra saw in them.
#[must_use]
pub fn save_question(project: &str, files: &[String], secret: &[String]) -> String {
    let warning = if secret.is_empty() {
        String::new()
    } else {
        format!(
            "\n\nLook at {} first. {} something that looks like a password or key. Once saved it is hard to take out, and it goes along when the project is published:\n{}\n\nAll the files:",
            if secret.len() == 1 {
                "this file"
            } else {
                "these files"
            },
            if secret.len() == 1 {
                "It holds"
            } else {
                "They hold"
            },
            listed(secret)
        )
    };
    format!(
        "Save these changes in {}? Sovra keeps the files below exactly as they are now in the project's own saved history, so the session's work can be brought in after them. Nothing else is saved, and the files themselves do not change.{warning}\n\n{}",
        quoted(folder_name(project)),
        listed(files)
    )
}

/// The question **Bring in anyway** asks: the files that hold something that looks
/// like a password or key, by name.
#[must_use]
pub fn secret_question(title: &str, files: &[String]) -> String {
    format!(
        "Bring the work of {} in with {}? Say yes only if what Sovra saw there is not a real password or key. Once it is in the project's saved history it is hard to take out, and it goes along when the project is published.\n\n{}",
        quoted(title),
        if files.len() == 1 {
            "this file"
        } else {
            "these files"
        },
        listed(files)
    )
}

/// Said on a paired phone that tries to put a file into the project's history in which
/// Sovra saw something like a password or key.
pub const PASSWORD_AT_THE_COMPUTER: &str = "Something in these files looks like a password or key. Look at them and finish this on the computer.";

/// Why only the person at the computer may ask for `command`, in words for the phone
/// that tried. `None`: a phone that controls the window may ask for it too.
///
/// What once went into a project's history is hard to take out. So a file with
/// something like a password in it, and the first saved state of a folder, take a yes
/// from someone who can look at the files.
#[must_use]
pub fn only_at_the_computer(command: &CodeCommand) -> Option<&'static str> {
    match command {
        CodeCommand::BringIn { include, .. } if !include.is_empty() => {
            Some(PASSWORD_AT_THE_COMPUTER)
        }
        CodeCommand::SaveProjectChanges { secret, .. } if !secret.is_empty() => {
            Some(PASSWORD_AT_THE_COMPUTER)
        }
        CodeCommand::StartAgent(AgentStart {
            starting_point: StartingPoint::Save(_),
            ..
        }) => Some(SAVE_AT_THE_COMPUTER),
        _ => None,
    }
}

/// One file to a line, every path made safe to show, and how many more there are.
fn listed(files: &[String]) -> String {
    let mut lines: Vec<String> = files
        .iter()
        .take(MAX_SAVE_FILES)
        .map(|path| format!("• {}", visible(path)))
        .collect();
    match files.len().saturating_sub(MAX_SAVE_FILES) {
        0 => {}
        1 => lines.push("• 1 more file".to_owned()),
        more => lines.push(format!("• {more} more files")),
    }
    lines.join("\n")
}

/// The question **Bring into project** asks before it changes the project:
/// the whole copy is considered, including edits the card may not have seen.
pub fn bring_question(agent: &str, project: &str, files: &[String]) -> String {
    // A card knows only some of the files and can include earlier edits.
    let mut question = format!(
        "Bring all changes from {} into {}? This updates the project files and saves a checkpoint.\n{}",
        quoted(agent),
        visible(folder_name(project)),
        visible(project),
    );
    if !files.is_empty() {
        question.push_str("\nFiles this session worked on include ");
        question.push_str(&files_named(files));
        question.push('.');
    }
    question
}

/// What the conversation says once an agent's work is in its project: in plain
/// words, without the name of the line of work it went to. Undo is not offered
/// after this: it would change only the agent's copy, not the project.
pub fn brought_in(agent: &str, project: &str) -> String {
    format!(
        "The changes from {} are in {} now. To take them out again, ask this session to change them back.",
        quoted(agent),
        folder_name(project)
    )
}

/// Whether **Save these changes** may run in `project` now: never while an agent is
/// working in that very folder, since its half-written files would be saved too.
pub fn may_save(board: &AgentBoard, project: &str) -> Result<(), &'static str> {
    if board.folder_in_use(project) {
        return Err(WORKING_IN_PROJECT);
    }
    Ok(())
}

/// Why **Save these changes** is refused while an agent works in the project folder.
pub const WORKING_IN_PROJECT: &str = "A session is working in the project folder itself right now. Wait for it to finish, then save these changes.";

/// Said when what would be saved is not what the person was shown.
pub const CHANGED: &str =
    "The project's unsaved changes are different now. Press Bring into project again to see them.";

/// The files to save: exactly the ones the person was shown, each still unsaved.
/// `dirty` is what the project folder has unsaved now, from the top of its folder.
pub fn files_to_save(listed: &[String], dirty: &[String]) -> Result<Vec<String>, &'static str> {
    if listed.is_empty() || listed.len() > MAX_SAVE_FILES {
        return Err(CHANGED);
    }
    let mut files = Vec::with_capacity(listed.len());
    for path in listed {
        if !safe_to_save(path) || !dirty.iter().any(|dirty| dirty == path) {
            return Err(CHANGED);
        }
        if !files.contains(path) {
            files.push(path.clone());
        }
    }
    Ok(files)
}

/// Whether `path` may be named to **Save these changes**: a path inside the project,
/// from its top, that git cannot take for an option and that shows as it is.
#[must_use]
pub fn safe_to_save(path: &str) -> bool {
    !path.is_empty()
        && !path.starts_with('/')
        && !path.starts_with('-')
        && !path.chars().any(char::is_control)
        && !path.split(['/', '\\']).any(|part| part == "..")
}

/// [`save_question`] for a screen that cannot ask the person again with other words
/// (a paired phone): only when every file shows exactly as it is named and may be
/// saved, so what the person agrees to is exactly what is saved, and only when none
/// holds something that looks like a password or key. `None` means the changes are
/// saved at the computer.
#[must_use]
pub fn save_question_shown_exactly(
    project: &str,
    files: &[String],
    secret: &[String],
) -> Option<String> {
    let exact = !files.is_empty()
        && secret.is_empty()
        && files.len() <= MAX_SAVE_FILES
        && files
            .iter()
            .all(|path| safe_to_save(path) && visible(path) == path.as_str());
    exact.then(|| save_question(project, files, &[]))
}

/// The titles of the agents of `project` working in their own copy on one of
/// `branches`, as named on the board.
#[must_use]
pub fn agents_on(board: &AgentBoard, project: &str, branches: &[String]) -> Vec<String> {
    let mut titles: Vec<String> = board
        .cards()
        .into_iter()
        .filter(|card| card.own_copy && card.project == project)
        .filter(|card| {
            card.branch
                .as_ref()
                .is_some_and(|branch| branches.contains(branch))
        })
        .map(|card| card.title.clone())
        .collect();
    titles.dedup();
    titles.truncate(MAX_AGENTS);
    titles
}

/// What a shortcut says when it cannot tell which agent is meant.
const NAME_IT: &str =
    "Enter the session number from the Sessions page (for example 2) or words from its name.";

/// The agent a `/bring-in` or `/update-copy` shortcut means: its number (`2`,
/// `agent 2`) or words of its title, among the agents in their own copy. With no
/// words, the one the person has open. The error says what to type instead.
pub fn pick_agent<'b>(
    board: &'b AgentBoard,
    words: &str,
    open: Option<&str>,
) -> Result<&'b AgentCard, String> {
    let copies: Vec<&AgentCard> = board
        .cards()
        .into_iter()
        .filter(|card| card.own_copy)
        .collect();
    if copies.is_empty() {
        return Err("No session works in its own copy of a project right now, so there is no work to bring in or copy to update.".to_owned());
    }
    let words = words.trim();
    if words.is_empty() {
        return open
            .and_then(|open| copies.iter().find(|card| card.id == open))
            .copied()
            .ok_or_else(|| NAME_IT.to_owned());
    }
    let number = words
        .trim_start_matches(|ch: char| !ch.is_ascii_digit())
        .parse::<u32>()
        .ok()
        .filter(|_| words.len() <= "session 999".len());
    if let Some(number) = number {
        return copies
            .iter()
            .find(|card| card.number == Some(number))
            .copied()
            .ok_or_else(|| format!("No session number {number} works in its own copy. {NAME_IT}"));
    }
    let wanted = words.to_lowercase();
    let found: Vec<&AgentCard> = copies
        .into_iter()
        .filter(|card| card.title.to_lowercase().contains(&wanted))
        .collect();
    match found.as_slice() {
        [one] => Ok(one),
        [] => Err(format!(
            "No session in its own copy is called “{}”. {NAME_IT}",
            visible(words)
        )),
        _ => Err(format!(
            "More than one session matches “{}”. {NAME_IT}",
            visible(words)
        )),
    }
}

#[cfg(test)]
#[path = "bring_in_tests.rs"]
mod tests;

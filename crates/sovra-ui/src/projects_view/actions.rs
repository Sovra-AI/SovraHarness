//! Open the same project controls as a click. Saving edits, picking files,
//! starting a recording and publishing a copy are still separate actions.
use super::{PageFocus, Panel, ProjectsView};
use gpui_kit::{Context, Window};
use sovra_core::{
    NavTab,
    code::board::folder_name,
    projects::{Project, ProjectAction},
};

fn unique<T>(mut matches: impl Iterator<Item = T>) -> Option<T> {
    matches.next().filter(|_| matches.next().is_none())
}

impl ProjectsView {
    pub(crate) fn review_removal(&mut self, id: &str, project: bool, cx: &mut Context<Self>) {
        self.seen = Some(id.to_owned());
        self.more = project;
        self.panel = if project {
            Panel::Closed
        } else {
            Panel::Sources
        };
        cx.notify();
    }
    pub(crate) fn open_from_chat(
        &mut self,
        project: &Project,
        action: ProjectAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use ProjectAction as A;
        let id = project.id.clone();
        self.seen = Some(id.clone());
        let remote = crate::remote_control_view::is_remote_input(cx);
        // The shell is still handling the submission. Wait for that borrow
        // to end, then check the destination again before opening anything.
        cx.defer_in(window, move |view, window, cx| {
            let Some(shell) = view.shell.upgrade() else { return };
            let state = &shell.read(cx).state;
            let Some(project) = state.projects.opened().filter(|p| {
                state.active_tab == NavTab::Projects && p.id == id && p.is_active()
            }) else {
                return;
            };
            view.board.archived = false;
            match action {
                A::Home => view.panel = Panel::Closed,
                A::Board => view.board_now(&id, cx),
                A::Agents => view.panel = Panel::Agents,
                A::Saved => view.artifacts_now(&id, cx),
                A::Recordings => view.recordings_now(&id, cx),
                A::Card(number) => {
                    let found = project
                        .find_card(number)
                        .map(|(board, card)| (board.id.clone(), card.clone()));
                    view.board_now(&id, cx);
                    if let Some((board_id, _)) = &found {
                        view.board.select_board(&id, board_id);
                    }
                    if view.board.editing(&id) {
                        view.say("Finish or cancel your current card before editing another one.".into(), cx);
                    } else if let Some((_, card)) = found {
                        if card.archived {
                            view.board.archived = true;
                            view.say("Restore this card before editing it.".into(), cx);
                        } else {
                            view.focus = PageFocus::Kept;
                            view.write_card(&id, Some(card), window, cx);
                        }
                    } else {
                        view.say("I couldn’t find that card. Choose one on the board.".into(), cx);
                    }
                }
                A::Meetings => view.meetings_now(&id, cx),
                A::EditMeeting(name) => {
                    let name = name.to_lowercase();
                    let meeting = unique(project.meetings.iter().filter(|m| m.title.trim().to_lowercase() == name))
                        .map(|m| m.id.clone());
                    view.meetings_now(&id, cx);
                    if view.meetings.editing(&id) {
                        view.say("Finish or cancel the open meeting draft first. Your notes are still here.".into(), cx);
                    } else if let Some(meeting) = meeting {
                        view.focus = PageFocus::Kept;
                        view.edit_meeting(&id, Some(&meeting), window, cx);
                    } else {
                        view.say("I couldn’t find just one meeting with that title. Choose one below.".into(), cx);
                    }
                }
                A::Files | A::Folder => {
                    view.add_now(&id, cx);
                    if remote {
                        view.say("Choose the files or folder on your computer.".into(), cx);
                    } else {
                        view.choose(action == A::Folder, window, cx);
                    }
                }
                A::Sources => view.panel = Panel::Sources,
                A::Add => view.add_now(&id, cx),
                A::Code => view.list_code(cx),
                A::OpenCode(name) => {
                    let key = name.to_lowercase();
                    let folder = unique(project.code_projects.iter().filter(|path| {
                        **path == name || folder_name(path).to_lowercase() == key
                    })).cloned();
                    if let Some(folder) = folder {
                        view.open_code(folder, None, cx);
                    } else {
                        view.list_code(cx);
                        view.say("I couldn’t match that name to just one linked coding project. Check the links below.".into(), cx);
                    }
                }
                A::ChooseChat => view.panel = Panel::Chats,
                A::Chats => view.panel = Panel::Conversations,
                A::Share(group) => view.review_share(&id, &group, cx),
                A::Rename => {
                    view.focus = PageFocus::Kept;
                    view.rename_project(project.name.clone(), window, cx);
                }
                A::Instructions => {
                    view.focus = PageFocus::Kept;
                    view.write_about(project.about.clone(), window, cx);
                }
                A::Record(source) => {
                    view.recording_source = source.unwrap_or_default();
                    view.panel = Panel::Record;
                }
                // These need a chat or explicit confirmation managed by the shell.
                A::Draft(_) | A::Artifact(_) | A::OpenChat(_) | A::NewChat | A::Delete
                | A::Remove(_) | A::ReviewSource(_) | A::OpenSource(_, _) | A::StopRecording => return,
            }
            cx.notify();
        });
    }
}

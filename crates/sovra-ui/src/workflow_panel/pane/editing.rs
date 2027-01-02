//! The card that is open on the board, and the list of steps at a **+**: what
//! the step editor reports, and the folder window it asks for.

use std::path::Path;

use gpui_kit::{App, Context, PathPromptOptions, Window};
use sovra_core::Pressed;
use sovra_core::workflow_desk::DeskCommand;
use sovra_core::workflows::StepId;

use super::{ChosenFile, FolderLookup, Keyboard, Sheet, WorkflowPane};
use crate::shell::Shell;
use crate::workflow_panel::{EditorSubject, FolderWindow, StepEditor, StepEditorEvent};

/// Where this pane's folder look-ups are numbered from. The Workflows page
/// counts its own requests up from one, and the helper's carry a mark in
/// their highest bit, so neither reaches these.
const FOLDER_REQUESTS: u64 = 1 << 32;

const NO_FOLDER_WINDOW: &str =
    "The folder window could not open on this computer. Type where the folder is instead.";
const NOT_FROM_A_PHONE: &str = "The folder window opens on the computer itself, where a phone \
     cannot see it. Type where the folder is instead.";
const UNREADABLE_FILE: &str = "The name of that file, or of a folder it is in, has letters Sovra \
     cannot read. Choose another file, or give it a simpler name.";
const UNREADABLE_FOLDER: &str = "The name of that folder has letters Sovra cannot read. Choose \
     another folder, or give that one a simpler name.";

fn name_of(path: &Path) -> Option<String> {
    Some(path.file_name()?.to_str()?.to_owned())
}

impl WorkflowPane {
    /// Whether a card or the list of steps is open on the board. The editor
    /// keeps what it had while an older run is looked at.
    pub(super) fn editing(&self, cx: &App) -> bool {
        !self.looking_at_the_past() && self.editor.read(cx).subject().is_some()
    }

    /// Opens a card, what starts the workflow, or the list a new step is
    /// chosen from. What was typed in another part and not saved is kept by the
    /// editor, so nothing is asked. The editor takes the keyboard itself.
    pub(super) fn open_editor(&mut self, subject: EditorSubject, cx: &mut Context<Self>) {
        self.running.stay();
        self.editor
            .update(cx, |editor, cx| editor.edit(subject, cx));
        self.menu_open = false;
        self.renaming = false;
        cx.notify();
    }

    /// What Sovra's helper is asked for, in the person's own words, and where
    /// in which workflow it goes.
    fn asks_for_a_step(&self, words: &str, cx: &App) -> String {
        use sovra_core::skills::without_shortcuts;
        let place = match self.editor.read(cx).subject() {
            Some(EditorSubject::NewStep(slot)) => {
                // The AI can have named the workflow and its steps.
                Some(without_shortcuts(
                    &self.board.read(cx).shown().place_words(slot),
                ))
            }
            Some(EditorSubject::Step(_) | EditorSubject::When | EditorSubject::Limits) | None => {
                None
            }
        };
        let title = without_shortcuts(&self.title);
        let words = words.trim();
        match place {
            Some(place) => {
                format!("In my workflow \u{201c}{title}\u{201d}, add a step {place}: {words}")
            }
            None => format!("In my workflow \u{201c}{title}\u{201d}, add a step: {words}"),
        }
    }

    pub(super) fn editor_event(
        &mut self,
        event: &StepEditorEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            StepEditorEvent::Edits(edits) => self.edit(edits.clone(), true, cx),
            StepEditorEvent::Close => {
                // An editor that was closed does not hear about what it sent
                // before: a refusal is then shown over the board.
                for sent in &mut self.in_flight {
                    sent.from_editor = false;
                }
                self.keyboard = Some(Keyboard::Board);
                // Run was pressed, and everything typed is saved.
                if let Some(now) = self.open_view(cx).map(|view| view.hash) {
                    self.send_press(now, cx);
                }
                cx.notify();
            }
            StepEditorEvent::Leave => {
                // The shell owns the slot this pane sits in, and changes the
                // pane in turn, so this runs once the pane's own update is
                // over.
                let shell = self.shell.clone();
                cx.defer(move |cx| {
                    shell.update(cx, Shell::close_workflow).ok();
                });
            }
            // The card is in sight, and it says so itself.
            StepEditorEvent::Asks => cx.notify(),
            StepEditorEvent::Remove(step) => {
                // The board knows what goes with the card, and says it here.
                self.board.update(cx, |board, cx| board.remove(step, cx));
            }
            StepEditorEvent::Move(step, to) => {
                self.board
                    .update(cx, |board, cx| board.move_card(step, to, cx));
            }
            StepEditorEvent::AskSovra(words) => {
                let words = self.asks_for_a_step(words, cx);
                // Its name and its steps are in them.
                let of = Pressed::Of(self.open_view(cx).and_then(|view| view.from_group));
                self.editor.update(cx, StepEditor::request_close);
                let shell = self.shell.clone();
                // The chat is the shell's, which changes this pane in turn.
                window.defer(cx, move |window, cx| {
                    shell
                        .update(cx, |shell, cx| shell.send_words_of(of, &words, window, cx))
                        .ok();
                });
            }
            StepEditorEvent::PickFolder { step, input } => {
                self.pick(step.clone(), input.clone(), None, cx);
            }
            StepEditorEvent::PickFile { step, folder, file } => {
                self.pick(step.clone(), folder.clone(), Some(file.clone()), cx);
            }
            StepEditorEvent::FolderTyped {
                step,
                input,
                location,
            } => self.use_folder(step, input, location, None, cx),
            StepEditorEvent::GoTo(subject) => self.go_to(subject.clone(), cx),
            StepEditorEvent::AskApp(command) => self.ask_app(command.clone(), cx),
            StepEditorEvent::OpenConnections => {
                // As for leaving: the shell changes this pane in turn.
                let shell = self.shell.clone();
                cx.defer(move |cx| {
                    shell.update(cx, Shell::open_connected_services).ok();
                });
            }
        }
    }

    /// Opens the part of the workflow something is put right in, and brings it
    /// into sight.
    pub(super) fn go_to(&mut self, subject: EditorSubject, cx: &mut Context<Self>) {
        self.sheet = Sheet::None;
        if self.looking_at_the_past() {
            self.let_go_of_the_run(cx);
        }
        self.board.update(cx, |board, cx| match &subject {
            EditorSubject::Step(step) => board.show_step(step, cx),
            EditorSubject::When | EditorSubject::Limits => board.show_start(cx),
            EditorSubject::NewStep(slot) => board.show_place(slot, cx),
        });
        self.open_editor(subject, cx);
    }

    /// Close and Back to chat were pressed. Returns whether the workflow can
    /// be put away now. When the person typed something that would be lost by
    /// it, the step editor saves what can be saved, asks once about what
    /// cannot, and says when it is done ([`StepEditorEvent::Leave`]).
    pub(super) fn may_leave(&mut self, cx: &mut Context<Self>) -> bool {
        if self.editor.update(cx, StepEditor::request_leave) {
            return true;
        }
        if self.editor.read(cx).is_asking() {
            // A sheet or an older run would stand in front of the question.
            self.sheet = Sheet::None;
            if self.looking_at_the_past() {
                self.running.shown = None;
            }
        }
        cx.notify();
        false
    }

    /// Opens the computer's own folder window for one input of one step, or
    /// its file window when the name of a `file` in that folder is wanted too.
    fn pick(&mut self, step: StepId, input: String, file: Option<String>, cx: &mut Context<Self>) {
        if crate::remote_control_view::is_remote_input(cx) {
            // The folder window is a window of the computer's own: a phone
            // can neither see it nor close it. From a phone the location is
            // typed instead.
            self.editor.update(cx, |editor, cx| {
                editor.folder_window_failed(&step, &input, NOT_FROM_A_PHONE, cx);
            });
            return;
        }
        if self.picking {
            // The editor says the window is open, and to choose there.
            return;
        }
        let selection = cx.prompt_for_paths(PathPromptOptions {
            files: file.is_some(),
            directories: file.is_none(),
            multiple: false,
            prompt: Some(
                match file {
                    Some(_) => "Choose this file",
                    None => "Choose this folder",
                }
                .into(),
            ),
        });
        let wanted = self.wanted.clone();
        self.picking = true;
        self.editor.update(cx, |editor, cx| {
            editor.set_folder_window(FolderWindow::Open, cx);
        });
        self.picker = Some(cx.spawn(async move |pane, cx| {
            let result = selection.await;
            let _ = pane.update(cx, |pane, cx| {
                pane.picking = false;
                pane.editor.update(cx, |editor, cx| {
                    editor.set_folder_window(FolderWindow::Closed, cx);
                });
                // The answer is about the workflow the window was opened for.
                if pane.wanted != wanted {
                    return;
                }
                match result {
                    Ok(Ok(Some(paths))) => match (paths.first(), file) {
                        (Some(path), None) => match path.to_str() {
                            Some(location) => {
                                pane.use_folder(&step, &input, location, None, cx);
                            }
                            None => pane.refuse_folder(&step, &input, UNREADABLE_FOLDER, cx),
                        },
                        (Some(path), Some(file)) => {
                            match (path.parent().and_then(Path::to_str), name_of(path)) {
                                (Some(location), Some(name)) => {
                                    let file = ChosenFile { input: file, name };
                                    pane.use_folder(&step, &input, location, Some(file), cx);
                                }
                                (None, _) | (_, None) => {
                                    pane.refuse_folder(&step, &input, UNREADABLE_FILE, cx);
                                }
                            }
                        }
                        (None, _) => {}
                    },
                    // Closed without choosing: nothing changes.
                    Ok(Ok(None)) => {}
                    Ok(Err(_)) | Err(_) => pane.editor.update(cx, |editor, cx| {
                        editor.folder_window_failed(&step, &input, NO_FOLDER_WINDOW, cx);
                    }),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn refuse_folder(&self, step: &StepId, input: &str, why: &str, cx: &mut Context<Self>) {
        self.editor.update(cx, |editor, cx| {
            editor.folder_refused(step, input, why, cx);
        });
    }

    /// Gives one input of one step the folder at `location`, chosen in the
    /// folder window or typed. A location the step could never take is
    /// refused at once, beside the input. Any other is looked for on the
    /// disk first, because a step is given the folder's real location: one
    /// reached through a shortcut is refused when the workflow runs.
    fn use_folder(
        &mut self,
        step: &StepId,
        input: &str,
        location: &str,
        file: Option<ChosenFile>,
        cx: &mut Context<Self>,
    ) {
        // A newer choice takes the place of one still being looked for, for
        // the same input. Those for other inputs go on.
        self.looking
            .retain(|lookup| lookup.step != *step || lookup.input != input);
        let fits = self.editor.update(cx, |editor, cx| {
            editor.folder_fits(step, input, location, cx)
        });
        if !fits {
            return;
        }
        self.lookups += 1;
        let request_id = FOLDER_REQUESTS + self.lookups;
        let sent = self.send(
            DeskCommand::ResolveFolder {
                request_id,
                location: location.to_owned(),
            },
            cx,
        );
        if sent {
            self.looking.push(FolderLookup {
                request_id,
                step: step.clone(),
                input: input.to_owned(),
                file,
            });
            self.editor
                .update(cx, |editor, cx| editor.folder_looking(step, input, cx));
        } else {
            self.problem = None;
            self.editor.update(cx, |editor, cx| {
                editor.folder_refused(step, input, super::NOT_READY, cx);
            });
        }
    }

    /// The desk's answer about a folder: its real location, which is given
    /// to the step, or why a workflow cannot use it, shown beside the input.
    /// An answer nobody is waiting for is let go: the workflow was closed, or
    /// the person gave the input something else meanwhile.
    pub(super) fn folder_found(
        &mut self,
        request_id: u64,
        folder: Result<&String, &str>,
        cx: &mut Context<Self>,
    ) {
        let Some(at) = self
            .looking
            .iter()
            .position(|lookup| lookup.request_id == request_id)
        else {
            return;
        };
        let FolderLookup {
            step, input, file, ..
        } = self.looking.remove(at);
        self.editor.update(cx, |editor, cx| {
            if !editor.awaits_folder(&step, &input) {
                return;
            }
            match folder {
                Ok(real) => match &file {
                    Some(file) => {
                        editor.file_picked(&step, (&input, real), (&file.input, &file.name), cx);
                    }
                    None => editor.folder_picked(&step, &input, real, cx),
                },
                Err(why) => editor.folder_refused(&step, &input, why, cx),
            }
        });
    }
}

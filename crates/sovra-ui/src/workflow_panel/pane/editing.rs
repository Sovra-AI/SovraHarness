//! The two ways to look at a workflow, and the step editor beside them.
//!
//! **Flow** is the picture and **Steps** is the step list. Both show the same
//! workflow, and each can do everything the other can. Opening a step or the
//! **When** from either opens the step editor: beside the picture or the list
//! where the pane has room for both, and in their place where it has not,
//! under a button that leads back. A new step is chosen in the editor too,
//! whichever of the two asked for it.

use std::path::Path;

use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme as _, Selectable as _, button::ButtonVariants as _, h_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    PathPromptOptions, Role, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _,
    div,
};
use sovra_core::workflow_desk::DeskCommand;
use sovra_core::workflows::StepId;

use super::{ChosenFile, FolderLookup, Keyboard, Reveal, Sheet, Tab, WorkflowPane};
use crate::design::{self, SovraStyled as _, Surface, WidthClass};
use crate::shell::Shell;
use crate::workflow_panel::step_words::wrapping_button;
use crate::workflow_panel::{
    EditorHeight, EditorSubject, FolderWindow, StepEditor, StepEditorEvent, StepsListEvent,
};

/// The text size from which the list is shown first: at one and a half times
/// the usual size the picture's words are small beside everything else.
const LARGE_TEXT_PERCENT: u16 = 150;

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

impl Tab {
    const fn title(self) -> &'static str {
        match self {
            Self::Flow => "Flow",
            Self::Steps => "Steps",
            Self::Runs => "Runs",
        }
    }

    const fn key(self) -> &'static str {
        match self {
            Self::Flow => "workflow-tab-flow",
            Self::Steps => "workflow-tab-steps",
            Self::Runs => "workflow-tab-runs",
        }
    }

    const fn icon(self) -> IconName {
        match self {
            Self::Flow => IconName::Workflow,
            Self::Steps => IconName::ListOrdered,
            Self::Runs => IconName::ScrollText,
        }
    }

    /// What the tab is, for a screen reader, and what Back says at a narrow
    /// size.
    const fn about(self) -> (&'static str, &'static str) {
        match self {
            Self::Flow => ("Flow: the workflow as a picture", "Back to the picture"),
            Self::Steps => ("Steps: the workflow as a list", "Back to the steps"),
            Self::Runs => ("Runs: every time it ran or was tried", "Back to its runs"),
        }
    }
}

impl WorkflowPane {
    /// The tab on screen: the one the person chose, and until they choose,
    /// the list where the pane is narrow or the text is large and the
    /// picture everywhere else. A workflow that was shown to be read, while it
    /// was being built or right after, is a picture at every width: it is drawn
    /// to be read there.
    pub(super) fn tab(&self, cx: &App) -> Tab {
        if self.shows_picture_first() {
            return Tab::Flow;
        }
        self.tab.unwrap_or_else(|| {
            let large_text = design::interface_scale(cx).percent() >= LARGE_TEXT_PERCENT;
            if large_text || self.width_class < WidthClass::Expanded {
                Tab::Steps
            } else {
                Tab::Flow
            }
        })
    }

    /// Whether the step editor is on screen with something in it. It keeps
    /// what it had while a run is looked at, and is there again after.
    pub(super) fn editing(&self, cx: &App) -> bool {
        self.running.shown.is_none()
            && self.tab(cx) != Tab::Runs
            && self.editor.read(cx).subject().is_some()
    }

    /// Whether the pane has room for the editor beside the picture or the
    /// list. Where it has not, the editor takes their place.
    pub(super) fn has_room_beside(&self) -> bool {
        self.width_class >= WidthClass::Expanded
    }

    /// Tells the editor how tall to be for where it sits: filling its place
    /// beside the picture or the list, or as tall as its form where it has
    /// their place to itself and the pane scrolls it.
    pub(super) fn fit_editor(&self, cx: &mut Context<Self>) {
        let height = if self.has_room_beside() {
            EditorHeight::Fills
        } else {
            EditorHeight::Grows
        };
        self.editor
            .update(cx, |editor, cx| editor.set_height(height, cx));
    }

    /// Where the keyboard goes back to from the editor: the tab on screen.
    pub(super) fn tab_keyboard(&self, cx: &App) -> Keyboard {
        match self.tab(cx) {
            Tab::Flow => Keyboard::Picture,
            Tab::Steps => Keyboard::Steps,
            Tab::Runs => Keyboard::Pane,
        }
    }

    fn choose_tab(&mut self, tab: Tab, cx: &mut Context<Self>) {
        if tab == Tab::Runs {
            self.running.stay();
            if self.tab != Some(Tab::Runs) {
                self.before_runs = if self.shows_picture_first() {
                    None
                } else {
                    self.tab
                };
            }
            // It was refused while Sovra was starting up.
            if self.running.is_unlisted() {
                self.list_runs(false, cx);
            }
        }
        self.tab = Some(tab);
        self.reading.tab_chosen = true;
        cx.notify();
    }

    /// Goes back from the list of runs to the picture or the steps.
    pub(super) fn leave_runs_tab(&mut self) {
        if self.tab == Some(Tab::Runs) {
            self.tab = self.before_runs.take();
            self.reading.tab_chosen = self.tab.is_some();
        }
    }

    /// Opens the step editor on a step, on what starts the workflow, or on
    /// the list a new step is chosen from. What was typed in another part and
    /// not saved is kept by the editor, so nothing is asked.
    pub(super) fn open_editor(&mut self, subject: EditorSubject, cx: &mut Context<Self>) {
        self.running.stay();
        self.leave_runs_tab();
        self.editor
            .update(cx, |editor, cx| editor.edit(subject, cx));
        self.more_open = false;
        self.renaming = false;
        self.keyboard = Some(Keyboard::Editor);
        self.reveal.set(Some(Reveal::Editor));
        cx.notify();
    }

    pub(super) fn list_event(&mut self, event: &StepsListEvent, cx: &mut Context<Self>) {
        if self.looking_at_a_run() {
            // The list says everything about a step of a run under it.
            if let StepsListEvent::SelectStep { step } | StepsListEvent::OpenStep { step } = event {
                self.select(Some(step.clone()), cx);
            }
            return;
        }
        match event {
            StepsListEvent::SelectStep { step } => {
                // The picture marks the same step, and an editor that is open
                // on a step beside the list follows the keyboard down it.
                self.selected = Some(step.clone());
                self.canvas
                    .update(cx, |canvas, cx| canvas.set_selected(Some(step.clone()), cx));
                self.editor.update(cx, |editor, cx| {
                    if matches!(editor.subject(), Some(EditorSubject::Step(_))) {
                        editor.edit(EditorSubject::Step(step.clone()), cx);
                    }
                });
                cx.notify();
            }
            StepsListEvent::OpenStep { step } => {
                self.select(Some(step.clone()), cx);
                self.open_editor(EditorSubject::Step(step.clone()), cx);
            }
            StepsListEvent::OpenWhen => {
                self.select(None, cx);
                self.open_editor(EditorSubject::When, cx);
            }
            StepsListEvent::AddStepAt { slot } => {
                self.open_editor(EditorSubject::NewStep(slot.clone()), cx);
            }
            StepsListEvent::Edits(edits) => self.edit(edits.clone(), false, cx),
        }
    }

    pub(super) fn editor_event(&mut self, event: &StepEditorEvent, cx: &mut Context<Self>) {
        match event {
            StepEditorEvent::Edits(edits) => self.edit(edits.clone(), true, cx),
            StepEditorEvent::Close => {
                // An editor that was closed does not hear about what it sent
                // before: a refusal is then shown under the tab.
                for sent in &mut self.in_flight {
                    sent.from_editor = false;
                }
                self.keyboard = Some(self.tab_keyboard(cx));
                // Try it or Run was pressed, and everything typed is saved.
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
            StepEditorEvent::Asks => {
                self.reveal.set(Some(Reveal::Editor));
                cx.notify();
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

    /// Opens the part of the workflow something is put right in, with its
    /// step picked in the picture and the list.
    pub(super) fn go_to(&mut self, subject: EditorSubject, cx: &mut Context<Self>) {
        let step = match &subject {
            EditorSubject::Step(step) => Some(step.clone()),
            EditorSubject::When | EditorSubject::Limits | EditorSubject::NewStep(_) => None,
        };
        self.sheet = Sheet::None;
        self.select(step, cx);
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
            // A sheet or a run would stand in front of the question.
            self.sheet = Sheet::None;
            self.running.shown = None;
            self.keyboard = Some(Keyboard::Editor);
            self.reveal.set(Some(Reveal::Editor));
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

    // -----------------------------------------------------------------------
    // Drawing
    // -----------------------------------------------------------------------

    /// The row over the picture or the list: the two tabs, or, where the
    /// editor has taken their place, the way back to them.
    pub(super) fn tab_row(&self, cx: &Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let shown = self.tab(cx);
        if self.editing(cx) && !self.has_room_beside() {
            let (_, back) = shown.about();
            return h_flex()
                .w_full()
                .min_w_0()
                .flex_shrink_0()
                .child(
                    wrapping_button("workflow-editor-back", IconName::ArrowLeft, back, cx)
                        .on_click(cx.listener(|pane, _, _, cx| {
                            pane.editor.update(cx, StepEditor::request_close);
                        }))
                        .map(design::in_sight),
                )
                .into_any_element();
        }
        h_flex()
            .id("workflow-tabs")
            .test_support()
            .role(Role::TabList)
            .aria_label("Ways to look at this workflow")
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .flex_wrap()
            .gap(t.space.compact)
            .children([Tab::Flow, Tab::Steps, Tab::Runs].map(|tab| {
                let current = tab == shown;
                let (about, _) = tab.about();
                // The tab on screen has a line under it as well as its look.
                div()
                    .flex_shrink_0()
                    .border_b_2()
                    .border_color(if current {
                        cx.theme().primary
                    } else {
                        cx.theme().transparent
                    })
                    .child(
                        design::button(tab.key(), tab.title(), cx)
                            .ghost()
                            .icon(tab.icon())
                            .selected(current)
                            .accessibility_label(if current {
                                format!("{about}. Showing")
                            } else {
                                about.to_owned()
                            })
                            .on_click(cx.listener(move |pane, _, _, cx| {
                                pane.choose_tab(tab, cx);
                            }))
                            .map(design::in_sight),
                    )
            }))
            .into_any_element()
    }

    /// The picture or the list, and the step editor when it is open: beside
    /// them where the pane is wide enough for both, in their place where it
    /// is not.
    pub(super) fn tab_body(&self, cx: &Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let editing = self.editing(cx);
        let beside = self.has_room_beside();
        let tab = self.tab(cx);
        if tab == Tab::Runs {
            // As tall as it is: the pane scrolls it with everything else.
            return div()
                .id("workflow-tab-body")
                .test_support()
                .w_full()
                .min_w_0()
                .flex_shrink_0()
                .child(self.runs_tab(cx))
                .into_any_element();
        }
        let looked_at = (!editing || beside).then(|| match tab {
            Tab::Flow => div()
                .id("workflow-picture")
                .test_support()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .child(self.canvas.clone()),
            Tab::Steps | Tab::Runs => div()
                .id("workflow-steps-tab")
                .test_support()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .child(self.list.clone()),
        });
        let editor = editing.then(|| {
            let frame = div()
                .id("workflow-editor")
                .test_support()
                .min_w_0()
                .min_h_0()
                .rounded(t.radius.card)
                .border_1()
                .border_color(cx.theme().border)
                .sovra_surface(Surface::Matte, cx)
                .overflow_hidden()
                .child(self.editor.clone());
            if beside {
                frame.flex_shrink_0().w(t.workflow.pane_editor_width)
            } else {
                frame.flex_1()
            }
        });
        let body = div()
            .id("workflow-tab-body")
            .test_support()
            .flex()
            .flex_row()
            .items_stretch()
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .gap(t.space.small);
        if editing && !beside {
            // The editor alone is as tall as its form, and the pane scrolls
            // it with everything else: nothing scrolls inside the pane's own
            // scrolling, which a short pane at a large text size could not
            // be used with.
            return body.children(editor).into_any_element();
        }
        // Its height is what is left in the pane, and never less than the
        // least a picture or a list can be read at. Without the zero minimum
        // it would take the height its content asks for, and push what is
        // under it out of the pane.
        body.min_h_0()
            .flex_grow_1()
            .flex_basis(t.workflow.pane_picture_min_height)
            .children(looked_at)
            .children(editor)
            .children(beside.then(|| self.run_step(cx)).flatten())
            .into_any_element()
    }
}

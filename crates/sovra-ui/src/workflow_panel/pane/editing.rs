//! The two ways to look at a workflow, and the step editor beside them.
//!
//! **Flow** is the picture and **Steps** is the step list. Both show the same
//! workflow, and each can do everything the other can. Opening a step or the
//! **When** from either opens the step editor: beside the picture or the list
//! where the pane has room for both, and in their place where it has not,
//! under a button that leads back. A new step is chosen in the editor too,
//! whichever of the two asked for it.

use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme as _, Selectable as _, button::ButtonVariants as _, h_flex};
use gpui_kit::{
    AnyElement, App, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    PathPromptOptions, Role, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _,
    div,
};
use sovra_core::workflows::{Edit, StepId};

use super::{Keyboard, Reveal, Tab, WorkflowPane};
use crate::design::{self, SovraStyled as _, Surface, WidthClass};
use crate::workflow_panel::step_words::wrapping_button;
use crate::workflow_panel::{EditorSubject, StepEditor, StepEditorEvent, StepsListEvent};

/// The text size from which the list is shown first: at one and a half times
/// the usual size the picture's words are small beside everything else.
const LARGE_TEXT_PERCENT: u16 = 150;

const NO_FOLDER_WINDOW: &str =
    "The folder window could not open on this computer. Type where the folder is instead.";
const NOT_FROM_A_PHONE: &str = "The folder window opens on the computer itself, where a phone \
     cannot see it. Type where the folder is instead.";
const UNREADABLE_FOLDER: &str = "The name of that folder has letters Sovra cannot read. Choose \
     another folder, or give that one a simpler name.";

impl Tab {
    const fn title(self) -> &'static str {
        match self {
            Self::Flow => "Flow",
            Self::Steps => "Steps",
        }
    }

    const fn key(self) -> &'static str {
        match self {
            Self::Flow => "workflow-tab-flow",
            Self::Steps => "workflow-tab-steps",
        }
    }

    const fn icon(self) -> IconName {
        match self {
            Self::Flow => IconName::Workflow,
            Self::Steps => IconName::ListOrdered,
        }
    }

    /// What the tab is, for a screen reader, and what Back says at a narrow
    /// size.
    const fn about(self) -> (&'static str, &'static str) {
        match self {
            Self::Flow => ("Flow: the workflow as a picture", "Back to the picture"),
            Self::Steps => ("Steps: the workflow as a list", "Back to the steps"),
        }
    }
}

impl WorkflowPane {
    /// The tab on screen: the one the person chose, and until they choose,
    /// the list where the pane is narrow or the text is large and the
    /// picture everywhere else.
    pub(super) fn tab(&self, cx: &App) -> Tab {
        self.tab.unwrap_or_else(|| {
            let large_text = design::interface_scale(cx).percent() >= LARGE_TEXT_PERCENT;
            if large_text || self.width_class < WidthClass::Expanded {
                Tab::Steps
            } else {
                Tab::Flow
            }
        })
    }

    /// Whether the step editor shows something.
    pub(super) fn editing(&self, cx: &App) -> bool {
        self.editor.read(cx).subject().is_some()
    }

    /// Whether the pane has room for the editor beside the picture or the
    /// list. Where it has not, the editor takes their place.
    fn has_room_beside(&self) -> bool {
        self.width_class >= WidthClass::Expanded
    }

    /// Where the keyboard goes back to from the editor: the tab on screen.
    pub(super) fn tab_keyboard(&self, cx: &App) -> Keyboard {
        match self.tab(cx) {
            Tab::Flow => Keyboard::Picture,
            Tab::Steps => Keyboard::Steps,
        }
    }

    fn choose_tab(&mut self, tab: Tab, cx: &mut Context<Self>) {
        self.tab = Some(tab);
        cx.notify();
    }

    /// Opens the step editor on a step, on what starts the workflow, or on
    /// the list a new step is chosen from. What was typed in another part and
    /// not saved is kept by the editor, so nothing is asked.
    pub(super) fn open_editor(&mut self, subject: EditorSubject, cx: &mut Context<Self>) {
        self.editor
            .update(cx, |editor, cx| editor.edit(subject, cx));
        self.more_open = false;
        self.renaming = false;
        self.keyboard = Some(Keyboard::Editor);
        self.reveal.set(Some(Reveal::Editor));
        cx.notify();
    }

    pub(super) fn list_event(&mut self, event: &StepsListEvent, cx: &mut Context<Self>) {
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
            StepEditorEvent::Edits(edits) => {
                // A step chosen from the editor's list is picked in the
                // picture and the list once the workflow holds it.
                if let Some(Edit::AddStep { step, .. }) = edits.first() {
                    self.adding = Some(step.id().clone());
                }
                self.edit(edits.clone(), true, cx);
            }
            StepEditorEvent::Close => {
                self.keyboard = Some(self.tab_keyboard(cx));
                cx.notify();
            }
            StepEditorEvent::PickFolder { step, input } => {
                self.pick_folder(step.clone(), input.clone(), cx);
            }
            StepEditorEvent::FolderTyped {
                step,
                input,
                location,
            } => self.use_folder(step, input, location, cx),
        }
    }

    /// Opens the computer's own folder window for one input of one step.
    fn pick_folder(&mut self, step: StepId, input: String, cx: &mut Context<Self>) {
        if self.picking {
            return;
        }
        if crate::remote_control_view::is_remote_input(cx) {
            // The folder window is a window of the computer's own: a phone
            // can neither see it nor close it. From a phone the location is
            // typed instead.
            self.editor.update(cx, |editor, cx| {
                editor.folder_window_failed(&step, &input, NOT_FROM_A_PHONE, cx);
            });
            return;
        }
        let selection = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Choose this folder".into()),
        });
        let wanted = self.wanted.clone();
        self.picking = true;
        self.picker = Some(cx.spawn(async move |pane, cx| {
            let result = selection.await;
            let _ = pane.update(cx, |pane, cx| {
                pane.picking = false;
                // The answer is about the workflow the window was opened for.
                if pane.wanted != wanted {
                    return;
                }
                match result {
                    Ok(Ok(Some(paths))) => match paths.first().map(|path| path.to_str()) {
                        Some(Some(location)) => pane.use_folder(&step, &input, location, cx),
                        Some(None) => pane.editor.update(cx, |editor, cx| {
                            editor.folder_refused(&step, &input, UNREADABLE_FOLDER, cx);
                        }),
                        None => {}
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

    /// Gives one input of one step the folder at `location`, chosen in the
    /// folder window or typed. The editor checks it the way the engine will,
    /// and reports the edit or says beside the input why it cannot be used.
    fn use_folder(&mut self, step: &StepId, input: &str, location: &str, cx: &mut Context<Self>) {
        self.editor.update(cx, |editor, cx| {
            editor.folder_picked(step, input, location, cx);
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
                        })),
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
            .children([Tab::Flow, Tab::Steps].map(|tab| {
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
                            })),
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
        let looked_at = (!editing || beside).then(|| match self.tab(cx) {
            Tab::Flow => div()
                .id("workflow-picture")
                .test_support()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .child(self.canvas.clone()),
            Tab::Steps => div()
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
        div()
            .id("workflow-tab-body")
            .test_support()
            .flex()
            .flex_row()
            .items_stretch()
            .w_full()
            .min_w_0()
            // Its height is what is left in the pane, and never less than
            // the least a picture, a list or a form can be read at. Without
            // the zero minimum it would take the height its content asks
            // for, and push what is under it out of the pane.
            .min_h_0()
            .flex_grow_1()
            .flex_shrink_0()
            .flex_basis(t.workflow.pane_picture_min_height)
            .gap(t.space.small)
            .children(looked_at)
            .children(editor)
            .into_any_element()
    }
}

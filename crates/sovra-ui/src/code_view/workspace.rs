//! Setup is a separate step from the editor-centred `OpenCode` workspace.

use super::{CodeView, Front, Page, Snapshot, Strip};
use crate::design::{self, SovraStyled as _, TextRole};
use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Selectable as _, button::ButtonVariants as _, h_flex,
    select::Select, v_flex,
};
use gpui_kit::{
    AnyElement, App, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window, div,
};
use sovra_core::code::{CallKind, CodeEntry, CodeSessionSummary};

impl CodeView {
    pub(super) fn toggle_output(&mut self, cx: &mut Context<Self>) {
        self.panels.output = !self.panels.output;
        if self.panels.output {
            self.front = Front::File;
            if !self.width_class.fits_side_pane() {
                self.files_open = Some(false);
            }
        }
        cx.notify();
    }

    pub(super) fn enter_environment(&mut self, cx: &mut Context<Self>) {
        let Some(session) = self.active(cx).filter(|session| session.model.is_some()) else {
            return;
        };
        if self.pending.is_some() {
            return;
        }
        self.workspace_session = Some(session.id.clone());
        self.page = Page::Session;
        self.panels.sessions = false;
        self.panels.strip = Strip::None;
        self.front = Front::File;
        self.files_open = None;
        self.request_folder(&session.id, "", false, cx);
        let _ = self.shell.update(cx, |shell, cx| {
            shell.state.history_collapsed = true;
            cx.notify();
        });
        cx.notify();
    }

    pub(super) fn setup_page(&mut self, snapshot: &Snapshot, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let session = snapshot.active.as_ref();
        let ready =
            session.is_some_and(|session| session.model.is_some()) && self.pending.is_none();
        let mut body = v_flex()
            .w_full()
            .max_w(t.layout.reading_width)
            .min_w_0()
            .gap(t.space.large)
            .p(t.space.large)
            .child(
                div()
                    .sovra_text(TextRole::PageTitle, cx)
                    .child("Set up your coding workspace"),
            )
            .child(
                div()
                    .whitespace_normal()
                    .sovra_text(TextRole::Body, cx)
                    .text_color(t.text_secondary)
                    .child("Choose your project folder and coding model, then enter the editor."),
            )
            .child(
                div()
                    .sovra_text(TextRole::SectionTitle, cx)
                    .child("1. Project folder"),
            );
        if let Some(session) = session {
            body = body.child(
                div()
                    .id("code-setup-folder")
                    .test_support()
                    .w_full()
                    .min_w_0()
                    .whitespace_normal()
                    .sovra_text(TextRole::Body, cx)
                    .child(session.folder.clone()),
            );
        }
        body = body
            .child(
                h_flex().flex_wrap().gap(t.space.small).child(
                    design::button(
                        "code-start-project",
                        if session.is_some() {
                            "Change folder"
                        } else {
                            "Choose folder"
                        },
                        cx,
                    )
                    .icon(IconName::FolderOpen)
                    .disabled(self.pending.is_some() || self.picking)
                    .on_click(cx.listener(Self::open_clicked)),
                ),
            )
            .child(self.folder_path_form(cx))
            .child(
                div()
                    .sovra_text(TextRole::SectionTitle, cx)
                    .child("2. Coding model"),
            )
            .child(
                div().w_full().h(t.layout.control_height).child(
                    Select::new(&self.model)
                        .cursor_pointer()
                        .id("code-model")
                        .accessibility_label("Coding model")
                        .disabled(session.is_none() || self.pending.is_some())
                        .size_full(),
                ),
            )
            .child(
                design::primary_button("code-enter-environment", "Enter coding environment", cx)
                    .icon(IconName::ArrowRight)
                    .disabled(!ready)
                    .on_click(cx.listener(|view, _, _, cx| view.enter_environment(cx))),
            );
        if session.is_some_and(|session| session.model.is_none()) {
            body = body.child(
                div()
                    .whitespace_normal()
                    .sovra_text(TextRole::Caption, cx)
                    .child("Choose the model you want to use before entering."),
            );
        }
        div()
            .id("code-workspace-scroll")
            .test_support()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .overflow_y_scroll()
            .child(h_flex().w_full().min_w_0().justify_center().child(body))
            .into_any_element()
    }

    pub(super) fn workspace_bar(
        &mut self,
        snapshot: &Snapshot,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let compact = self.width_class == design::WidthClass::Compact;
        let session = snapshot.active.as_ref();
        let mut bar = h_flex()
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .items_center()
            .gap(t.space.compact)
            .px(t.space.small)
            .py(t.space.compact)
            .border_b_1()
            .border_color(cx.theme().border)
            .child(
                design::button("code-toggle-sessions", "", cx)
                    .ghost()
                    .icon(IconName::PanelsTopLeft)
                    .accessibility_label("Projects")
                    .tooltip("Projects")
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.panels.sessions = !view.panels.sessions;
                        cx.notify();
                    })),
            );
        if self.page == Page::Session {
            bar = bar
                .child(
                    design::button("code-toggle-files", "", cx)
                        .ghost()
                        .icon(IconName::FolderOpen)
                        .accessibility_label("Files")
                        .tooltip("Files · Cmd/Ctrl+B")
                        .on_click(cx.listener(|view, _, _, cx| {
                            view.files_open =
                                Some(!view.files_open.unwrap_or(view.width_class.fits_side_pane()));
                            cx.notify();
                        })),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .sovra_text(TextRole::Caption, cx)
                        .child(session.map_or("Code", |s| s.title.as_str()).to_owned()),
                )
                .child(
                    design::button("code-show-editor", if compact { "" } else { "Editor" }, cx)
                        .ghost()
                        .icon(IconName::Code)
                        .accessibility_label("Editor")
                        .selected(self.front == Front::File)
                        .on_click(cx.listener(|view, _, _, cx| {
                            view.front = Front::File;
                            if !view.width_class.fits_side_pane() {
                                view.files_open = Some(false);
                            }
                            cx.notify();
                        })),
                )
                .child(
                    design::button("code-show-chat", if compact { "" } else { "OpenCode" }, cx)
                        .ghost()
                        .icon(IconName::MessageCircle)
                        .accessibility_label("OpenCode assistant")
                        .selected(self.front == Front::Chat)
                        .on_click(cx.listener(|view, _, _, cx| {
                            view.front = Front::Chat;
                            if !view.width_class.fits_side_pane() {
                                view.files_open = Some(false);
                            }
                            cx.notify();
                        })),
                )
                .child(
                    design::button("code-toggle-output", "", cx)
                        .ghost()
                        .icon(IconName::SquareTerminal)
                        .accessibility_label("Command output")
                        .tooltip("Command output · Cmd/Ctrl+J")
                        .selected(self.panels.output)
                        .on_click(cx.listener(|view, _, _, cx| {
                            view.toggle_output(cx);
                        })),
                )
                .child(
                    design::button("code-more", "", cx)
                        .ghost()
                        .icon(IconName::GitBranch)
                        .accessibility_label("Git and project settings")
                        .tooltip("Git and project settings")
                        .on_click(cx.listener(|view, _, _, cx| {
                            view.panels.strip = view.panels.strip.toggle(Strip::More);
                            view.front = Front::Chat;
                            if !view.width_class.fits_side_pane() {
                                view.files_open = Some(false);
                            }
                            cx.notify();
                        })),
                )
                .child(
                    design::button("code-project-setup", "", cx)
                        .ghost()
                        .icon(IconName::Settings)
                        .accessibility_label("Project setup")
                        .tooltip("Project folder and coding model")
                        .on_click(cx.listener(|view, _, _, cx| {
                            view.page = Page::Start;
                            cx.notify();
                        })),
                );
        } else {
            bar = bar.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .sovra_text(TextRole::SectionTitle, cx)
                    .child("Code"),
            );
        }
        bar.into_any_element()
    }

    pub(super) fn coding_environment(
        &mut self,
        snapshot: &Snapshot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(session) = snapshot.active.as_ref() else {
            return self.setup_page(snapshot, cx);
        };
        let t = design::tokens(cx);
        let side = self.width_class.fits_side_pane();
        let files_open = self.files_open.unwrap_or(side);
        if self.panels.sessions {
            return self.sessions(snapshot, cx);
        }
        if !side && files_open {
            return self.files_pane(session, true, cx);
        }
        let editor = self
            .editor_pane(session, side, window, cx)
            .unwrap_or_else(|| Self::empty_editor(cx));
        let show_chat = side || self.front == Front::Chat;
        let show_editor = side || self.front == Front::File;
        let mut row = h_flex().flex_1().min_w_0().min_h_0().items_stretch();
        if side && files_open {
            row = row.child(
                v_flex()
                    .w(t.layout.sidebar_width)
                    .flex_shrink_0()
                    .min_h_0()
                    .border_r_1()
                    .border_color(cx.theme().border)
                    .child(self.files_pane(session, false, cx)),
            );
        }
        if show_editor {
            let mut middle = v_flex()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .overflow_hidden()
                .child(editor);
            if self.panels.output {
                middle = middle.child(self.output_panel(session, cx));
            }
            row = row.child(middle);
        }
        if show_chat {
            let chat = self.project(snapshot, window, cx);
            let mut pane = v_flex()
                .id("code-helper-pane")
                .test_support()
                .min_w_0()
                .min_h_0()
                .overflow_hidden()
                .border_l_1()
                .border_color(cx.theme().border)
                .child(
                    h_flex()
                        .flex_shrink_0()
                        .px(t.space.medium)
                        .py(t.space.small)
                        .child(
                            div()
                                .sovra_text(TextRole::SectionTitle, cx)
                                .child("OpenCode"),
                        ),
                )
                .child(chat);
            pane = if side {
                pane.w(t.layout.companion_width).flex_shrink_0()
            } else {
                pane.flex_1()
            };
            row = row.child(pane);
        }
        row.into_any_element()
    }

    fn empty_editor(cx: &App) -> AnyElement {
        let t = design::tokens(cx);
        v_flex()
            .id("code-editor-pane")
            .test_support()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .items_center()
            .justify_center()
            .gap(t.space.medium)
            .p(t.space.large)
            .child(
                div()
                    .sovra_text(TextRole::SectionTitle, cx)
                    .child("Open a file to start editing"),
            )
            .child(
                div()
                    .whitespace_normal()
                    .sovra_text(TextRole::Body, cx)
                    .text_color(t.text_secondary)
                    .child("Choose a file in the explorer, or press Cmd/Ctrl+P to find one."),
            )
            .into_any_element()
    }

    fn output_panel(&self, session: &CodeSessionSummary, cx: &App) -> AnyElement {
        let t = design::tokens(cx);
        let entries = self
            .shell
            .upgrade()
            .and_then(|shell| {
                shell
                    .read(cx)
                    .state
                    .code
                    .transcripts
                    .get(&session.id)
                    .map(|transcript| transcript.entries.clone())
            })
            .unwrap_or_default();
        let mut output = v_flex().w_full().min_w_0().gap(t.space.small);
        let mut any = false;
        for entry in entries {
            if let CodeEntry::Call(call) = entry
                && call.kind == CallKind::Command
            {
                any = true;
                output = output
                    .child(
                        div()
                            .min_w_0()
                            .whitespace_normal()
                            .sovra_text(TextRole::Caption, cx)
                            .child(call.summary),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .whitespace_normal()
                            .font_family(cx.theme().mono_font_family.clone())
                            .child(call.output),
                    );
            }
        }
        if !any {
            output = output
                .child("Command output will appear here when OpenCode runs your project or tests.");
        }
        v_flex()
            .id("code-output-panel")
            .test_support()
            .w_full()
            .min_w_0()
            .h(t.diff.max_height)
            .max_h(gpui_kit::relative(0.4))
            .flex_shrink_0()
            .border_t_1()
            .border_color(cx.theme().border)
            .child(
                div()
                    .px(t.space.medium)
                    .py(t.space.small)
                    .sovra_text(TextRole::Caption, cx)
                    .child("OUTPUT"),
            )
            .child(
                div()
                    .id("code-output-scroll")
                    .test_support()
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .overflow_y_scroll()
                    .p(t.space.medium)
                    .child(output),
            )
            .into_any_element()
    }
}

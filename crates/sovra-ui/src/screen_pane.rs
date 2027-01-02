//! The screen open beside a chat: an interface an AI made for this person. The page
//! itself is the same sealed browser plugin pages use. Every question about it is asked
//! in Sovra's own controls around the page, where the page cannot imitate an answer.

use gpui_kit::component::{ActiveTheme as _, Selectable as _, h_flex, v_flex};
use gpui_kit::{
    AppContext as _, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, div,
    prelude::FluentBuilder as _,
};
use sovra_core::artifacts::{Artifact, ArtifactCommand};
use sovra_core::mcp::ToolAccess;
use sovra_core::plugins::WorkspaceOutcome;
use sovra_core::screens::{
    ScreenCommand, ScreenEvent, ScreenQuestion, ScreenSpec, UNKEPT_SCREEN_MESSAGE,
};
use sovra_core::skills::without_shortcuts;
use sovra_core::{Command, NavTab, Pressed};

use crate::RuntimeClient;
use crate::design::{self, SovraStyled as _, Surface, TextRole};
use crate::plugin_workspace::WorkspaceView;
use crate::shell::Shell;
use crate::side_pane::SidePane;

/// What a screen can reach, in the words the Plugins page and website use for the sealed box.
const SCREEN_SEALED_BOX: &str = "This screen runs in a sealed box. It has no internet access, can only ask for what you allowed, and shows you anything that makes a change first.";

pub(crate) struct ScreenPane {
    open: Option<OpenScreen>,
    next_request: u64,
    /// The pane's own width, so a narrow pane keeps its toolbar to as few rows as it can.
    width_class: design::WidthClass,
}

impl Default for ScreenPane {
    fn default() -> Self {
        Self {
            open: None,
            next_request: 0,
            // Smallest first: the probe widens it on the first frame.
            width_class: design::WidthClass::Compact,
        }
    }
}

struct OpenScreen {
    id: String,
    /// The chat it is shown beside; another chat does not show it.
    chat: String,
    request: u64,
    stage: Stage,
    question: Option<(u64, u32, ScreenQuestion)>,
    /// The change the person just agreed to, until the service answers.
    changing: Option<u32>,
    problems: Vec<String>,
    showing: Showing,
    confirm_remove: bool,
}

/// What the pane shows of a live screen. One at a time: pointing at a part needs the page.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Showing {
    Screen,
    Code,
    /// Waiting for the person to press the part they want changed.
    Picking,
}

enum Stage {
    Opening,
    /// Label, service and what the service says about each thing it wants to see.
    Permission(Vec<(String, String, ToolAccess)>),
    Live(u64, Entity<WorkspaceView>),
    Stopped(String),
}

fn send(command: ScreenCommand, cx: &gpui_kit::App) -> bool {
    cx.global::<RuntimeClient>()
        .0
        .send(Command::Screens(command))
        .is_ok()
}

impl Shell {
    /// Opens a saved screen beside the current chat.
    pub(crate) fn open_screen(&mut self, id: &str, cx: &mut Context<Self>) {
        self.select_tab(NavTab::Chat, cx);
        // The person pressed its card, so the keyboard goes to the screen.
        self.side.ask(SidePane::Screen);
        self.start_screen(id.to_owned(), false, cx);
    }

    fn start_screen(&mut self, id: String, allow: bool, cx: &mut Context<Self>) {
        self.screen.next_request += 1;
        let request_id = self.screen.next_request;
        let chat = self.state.session_id.clone();
        // A changed screen opens again at the size the person chose for it.
        let full = self.side.is_full(SidePane::Screen)
            && self.screen.open.as_ref().is_some_and(|open| open.id == id);
        // Dropping the old page closes its session before the new one opens.
        self.screen.open = None;
        let (opening, session_id) = (id.clone(), chat.clone());
        let sent = send(
            if allow {
                ScreenCommand::Allow {
                    id: opening,
                    session_id,
                    request_id,
                }
            } else {
                ScreenCommand::Open {
                    id: opening,
                    session_id,
                    request_id,
                }
            },
            cx,
        );
        self.screen.open = Some(OpenScreen {
            id,
            chat,
            request: request_id,
            stage: if sent {
                Stage::Opening
            } else {
                Stage::Stopped("Sovra is not ready yet. Try again shortly.".into())
            },
            question: None,
            changing: None,
            problems: Vec::new(),
            showing: Showing::Screen,
            confirm_remove: false,
        });
        self.side.open(SidePane::Screen);
        self.side.set_full(SidePane::Screen, full);
        cx.notify();
    }

    /// Lets go of the screen and gives its place beside the chat back.
    pub(crate) fn drop_screen(&mut self) {
        self.screen.open = None;
        self.side.close(SidePane::Screen);
    }

    /// Closes the open screen with its window. Says which one it was when its page was
    /// up and belongs to the chat that is open; its card in the chat opens any other.
    pub(crate) fn take_screen(&mut self, cx: &mut Context<Self>) -> Option<String> {
        let live = |open: &OpenScreen| matches!(open.stage, Stage::Live(..) | Stage::Opening);
        if !self.screen.open.as_ref().is_some_and(live) {
            return None;
        }
        let open = self.screen.open.take()?;
        self.side.close(SidePane::Screen);
        if let Stage::Live(_, page) = &open.stage {
            page.update(cx, |page, _| page.close_page());
        }
        (open.chat == self.state.session_id).then_some(open.id)
    }

    pub(crate) fn reopen_screen(&mut self, id: String, cx: &mut Context<Self>) {
        if self.state.route == sovra_core::ScreenRoute::MainWorkspace && self.screen.open.is_none()
        {
            self.start_screen(id, false, cx);
        }
    }

    fn shown_screen(&self) -> Option<&OpenScreen> {
        self.screen
            .open
            .as_ref()
            .filter(|open| open.chat == self.state.session_id && self.state.showing_chat())
    }

    /// The page Development mode may inspect while the screen is on show.
    pub(crate) fn development_screen(&self) -> Option<Entity<WorkspaceView>> {
        match self.shown_screen() {
            Some(OpenScreen {
                stage: Stage::Live(_, view),
                showing: Showing::Screen | Showing::Picking,
                ..
            }) => Some(view.clone()),
            _ => None,
        }
    }

    /// A native page covers anything drawn over it, so it steps aside when asked to.
    pub(crate) fn sync_screen(&self, uncovered: bool, cx: &mut Context<Self>) {
        if let Some(OpenScreen {
            stage: Stage::Live(_, view),
            ..
        }) = &self.screen.open
        {
            let visible = uncovered && self.development_screen().is_some();
            view.update(cx, |view, _| view.set_visible(visible));
        }
    }

    pub(crate) fn screen_event(&mut self, event: &ScreenEvent, cx: &mut Context<Self>) {
        if let ScreenEvent::Ready { id, session_id } = event {
            if *session_id == self.state.session_id {
                self.start_screen(id.clone(), false, cx);
            }
            return;
        }
        if let ScreenEvent::Opened {
            request_id,
            session,
            page,
            ..
        } = event
        {
            let wanted = self
                .screen
                .open
                .as_ref()
                .is_some_and(|open| open.request == *request_id);
            if !wanted {
                send(ScreenCommand::Close { session: *session }, cx);
                return;
            }
            let client = cx.global::<RuntimeClient>().0.clone();
            let (session, page) = (*session, page.clone());
            let view = cx.new(|cx| WorkspaceView::screen(session, page, client, cx));
            if let Some(open) = &mut self.screen.open {
                open.stage = Stage::Live(session, view);
            }
            cx.notify();
            return;
        }
        let mut words = None;
        let Some(open) = &mut self.screen.open else {
            return;
        };
        let live = match &open.stage {
            Stage::Live(session, view) => Some((*session, view.clone())),
            Stage::Opening | Stage::Permission(_) | Stage::Stopped(_) => None,
        };
        let is_live = |session: &u64| live.as_ref().is_some_and(|(id, _)| id == session);
        match event {
            ScreenEvent::NeedsPermission {
                request_id,
                sources,
                ..
            } if *request_id == open.request => open.stage = Stage::Permission(sources.clone()),
            ScreenEvent::Failed {
                request_id,
                message,
            } if *request_id == open.request => open.stage = Stage::Stopped(message.clone()),
            ScreenEvent::Replied { session, reply } if is_live(session) => {
                if open
                    .question
                    .as_ref()
                    .is_some_and(|(_, request, _)| *request == reply.request_id)
                {
                    open.question = None;
                }
                if let Some((_, view)) = &live {
                    view.update(cx, |view, cx| view.screen_reply(reply, cx));
                    if open.changing == Some(reply.request_id) {
                        open.changing = None;
                        if matches!(reply.outcome, WorkspaceOutcome::Ok { .. }) {
                            view.update(cx, |view, _| view.changed());
                        }
                    }
                }
            }
            ScreenEvent::Ask {
                session,
                request,
                question,
            } if is_live(session) => open.question = Some((*session, *request, question.clone())),
            ScreenEvent::Problem { session, message } if is_live(session) => {
                if open.problems.len() < 8 && !open.problems.contains(message) {
                    open.problems.push(message.clone());
                }
            }
            ScreenEvent::Picked { session, part } if is_live(session) => {
                open.showing = Showing::Screen;
                let part = without_shortcuts(part);
                words = Some((format!("On my screen, change {part}: "), part));
            }
            ScreenEvent::Draft { session, text } if is_live(session) => {
                let text = without_shortcuts(text);
                words = Some((text.clone(), text));
            }
            ScreenEvent::Closed { session, reason } if is_live(session) => {
                open.stage = Stage::Stopped(reason.clone());
            }
            ScreenEvent::Ready { .. }
            | ScreenEvent::Opened { .. }
            | ScreenEvent::NeedsPermission { .. }
            | ScreenEvent::Failed { .. }
            | ScreenEvent::Replied { .. }
            | ScreenEvent::Ask { .. }
            | ScreenEvent::Problem { .. }
            | ScreenEvent::Picked { .. }
            | ScreenEvent::Draft { .. }
            | ScreenEvent::Closed { .. } => {}
        }
        if let Some((words, theirs)) = words {
            self.add_to_composer(&words, cx);
            let made_with = (self.screen.open.as_ref())
                .and_then(|open| self.saved_screen(&open.id))
                .and_then(|screen| screen.source.from_group());
            self.state.put_in_the_box(&theirs, made_with);
            // The AI wrote the screen, and so what it says here.
            self.put_not_typed(vec![theirs]);
            self.uncover_chat();
        }
        cx.notify();
    }

    /// In a small window the screen covers the chat, so it steps aside when the next
    /// step is there. Its card in the chat, or the next change, opens it again.
    fn uncover_chat(&mut self) {
        // Full size hides the chat too, where the next step is; the slot ends it.
        if self.side.uncover_chat(SidePane::Screen) {
            self.drop_screen();
        }
    }

    /// Adds words after anything already typed; the person still presses Send.
    fn add_to_composer(&mut self, words: &str, cx: &mut Context<Self>) {
        let typed = self.draft_in_the_box(cx).trim_end().to_owned();
        self.pending_composer_text = Some(if typed.is_empty() {
            words.to_owned()
        } else {
            format!("{typed}\n{words}")
        });
        cx.notify();
    }

    fn answer_screen(&mut self, allow: bool, cx: &mut Context<Self>) {
        let Some((session, request, question)) = self
            .screen
            .open
            .as_mut()
            .and_then(|open| open.question.take())
        else {
            return;
        };
        send(
            ScreenCommand::Answer {
                session,
                request,
                allow,
            },
            cx,
        );
        match question {
            ScreenQuestion::Link(url) if allow => cx.open_url(&url),
            ScreenQuestion::Change(_) if allow => {
                if let Some(open) = &mut self.screen.open {
                    open.changing = Some(request);
                }
            }
            ScreenQuestion::Link(_) | ScreenQuestion::Change(_) => {}
        }
        cx.notify();
    }

    fn pick_on_screen(&mut self, cx: &mut Context<Self>) {
        let Some(open) = &mut self.screen.open else {
            return;
        };
        let Stage::Live(_, view) = &open.stage else {
            return;
        };
        open.showing = if open.showing == Showing::Picking {
            Showing::Screen
        } else {
            Showing::Picking
        };
        let on = open.showing == Showing::Picking;
        // What to do with the part is said in the chat, so it must be in view.
        if on {
            self.side.set_full(SidePane::Screen, false);
        }
        view.update(cx, |view, _| view.pick(on));
        cx.notify();
    }

    fn remove_screen(&mut self, cx: &mut Context<Self>) {
        let Some(open) = &mut self.screen.open else {
            return;
        };
        if !open.confirm_remove {
            open.confirm_remove = true;
            cx.notify();
            return;
        }
        let id = open.id.clone();
        self.drop_screen();
        let _ = cx
            .global::<RuntimeClient>()
            .0
            .send(Command::Artifacts(ArtifactCommand::Delete { id }));
        cx.notify();
    }

    fn saved_screen(&self, id: &str) -> Option<&Artifact> {
        self.state
            .artifacts
            .artifacts
            .iter()
            .find(|artifact| artifact.id == id)
    }

    /// The pane, when the chat on show has a screen open.
    pub(crate) fn render_screen(&self, cx: &mut Context<Self>) -> Option<gpui_kit::AnyElement> {
        let open = self.shown_screen()?;
        let t = design::tokens(cx);
        let body = match &open.stage {
            _ if open.showing == Showing::Code => self.screen_code(&open.id, cx),
            Stage::Opening => line("screen-opening", "Opening…", cx),
            Stage::Permission(sources) => Self::screen_permission(&open.id, sources, cx),
            Stage::Live(_, view) => view.clone().into_any_element(),
            Stage::Stopped(message) => line("screen-stopped", message, cx),
        };
        // With large text in a small window the buttons above take most of the height,
        // so while it asks, the pane scrolls as one and Allow stays within reach.
        let asking = open.showing != Showing::Code && matches!(open.stage, Stage::Permission(_));
        Some(
            v_flex()
                .id("screen-pane")
                .test_support()
                .relative()
                .size_full()
                .min_w_0()
                .min_h_0()
                .when(
                    asking,
                    gpui_kit::StatefulInteractiveElement::overflow_y_scroll,
                )
                .sovra_surface(Surface::Canvas, cx)
                .child(design::width_probe(cx, |shell: &mut Self| {
                    &mut shell.screen.width_class
                }))
                .child(self.screen_toolbar(open, cx))
                .children(Self::screen_question(open, cx))
                .children(self.screen_problem(open, cx))
                .children((open.showing == Showing::Picking).then(|| {
                    line(
                        "screen-picking",
                        "Press the part you want to change, then say what to do in the chat.",
                        cx,
                    )
                }))
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .map(|body| {
                            if asking {
                                body.flex_shrink_0()
                            } else {
                                body.flex_1().min_h_0().overflow_hidden()
                            }
                        })
                        .border_t_1()
                        .border_color(cx.theme().border)
                        .child(body),
                )
                .p(t.space.compact)
                .into_any_element(),
        )
    }

    fn screen_toolbar(
        &self,
        open: &OpenScreen,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let t = design::tokens(cx);
        let saved = self.saved_screen(&open.id);
        let title = saved.map_or("Your screen", |screen| screen.title.as_str());
        let kept = saved.is_none_or(|screen| screen.source.message_id != UNKEPT_SCREEN_MESSAGE);
        let previous = saved.and_then(|screen| screen.versions.len().checked_sub(1));
        let live = matches!(open.stage, Stage::Live(..));
        let full = self.side.is_full(SidePane::Screen);
        let (keep, undo, again) = (open.id.clone(), open.id.clone(), open.id.clone());
        let name = h_flex()
            .w_full()
            .min_w_0()
            .items_center()
            .gap(t.space.compact)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_ellipsis()
                    .sovra_text(TextRole::SectionTitle, cx)
                    .child(title.to_owned()),
            )
            // A small window shows the screen over the chat already.
            .children(self.side.docked().then(|| {
                design::button(
                    "screen-full",
                    if full { "Show the chat" } else { "Full size" },
                    cx,
                )
                .accessibility_label(if full {
                    "Make the screen smaller and show the chat beside it"
                } else {
                    "Make the screen fill the window"
                })
                .on_click(cx.listener(|shell, _, _, cx| {
                    shell.toggle_side_pane_full(SidePane::Screen, cx);
                }))
            }))
            .child(
                design::button("screen-close", "Close", cx)
                    .accessibility_label("Close this screen and go back to the chat")
                    .on_click(cx.listener(|shell, _, _, cx| {
                        shell.drop_screen();
                        cx.notify();
                    })),
            );
        let actions =
            h_flex()
                .w_full()
                .min_w_0()
                .flex_wrap()
                .items_center()
                .gap(t.space.compact)
                .children((!kept).then(|| {
                    design::primary_button("screen-keep", "Keep", cx)
                        .accessibility_label("Keep this screen in your saved work")
                        .on_click(move |_, _, cx| {
                            send(ScreenCommand::Keep { id: keep.clone() }, cx);
                        })
                }))
                .children((live && open.showing != Showing::Code).then(|| {
                    design::button("screen-change", "Change", cx)
                        .selected(open.showing == Showing::Picking)
                        .accessibility_label("Point at a part of this screen to change it")
                        .on_click(cx.listener(|shell, _, _, cx| shell.pick_on_screen(cx)))
                }))
                .children(previous.map(|version| {
                    design::button("screen-undo", "Undo", cx)
                        .accessibility_label("Put the previous version of this screen back")
                        .on_click(move |_, _, cx| {
                            send(
                                ScreenCommand::Restore {
                                    id: undo.clone(),
                                    version,
                                },
                                cx,
                            );
                        })
                }))
                .children(matches!(open.stage, Stage::Stopped(_)).then(|| {
                    design::button("screen-reopen", "Reopen", cx).on_click(cx.listener(
                        move |shell, _, _, cx| shell.start_screen(again.clone(), false, cx),
                    ))
                }))
                .child(
                    design::button(
                        "screen-code",
                        if open.showing == Showing::Code {
                            "See the screen"
                        } else {
                            "See the code"
                        },
                        cx,
                    )
                    .on_click(cx.listener(|shell, _, _, cx| {
                        if let Some(open) = &mut shell.screen.open {
                            if open.showing == Showing::Picking
                                && let Stage::Live(_, view) = &open.stage
                            {
                                view.update(cx, |view, _| view.pick(false));
                            }
                            open.showing = if open.showing == Showing::Code {
                                Showing::Screen
                            } else {
                                Showing::Code
                            };
                        }
                        cx.notify();
                    })),
                )
                .child(
                    design::button(
                        "screen-remove",
                        if open.confirm_remove {
                            "Click again to delete"
                        } else if kept {
                            "Delete"
                        } else {
                            "Throw away"
                        },
                        cx,
                    )
                    .on_click(cx.listener(|shell, _, _, cx| shell.remove_screen(cx))),
                )
                .child(crate::plugin_browser::sealed_box_button(
                    "screen-sealed-box",
                    SCREEN_SEALED_BOX,
                    sovra_core::screens::SCREEN_SAFETY_GUIDE,
                    self.screen.width_class < design::WidthClass::Expanded,
                    cx,
                ));
        v_flex()
            .id("screen-toolbar")
            .test_support()
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .gap(t.space.compact)
            .p(t.space.compact)
            .child(name)
            .child(actions)
    }

    fn screen_question(
        open: &OpenScreen,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let (_, _, question) = open.question.as_ref()?;
        let t = design::tokens(cx);
        let (title, detail, yes) = match question {
            ScreenQuestion::Change(detail) => (
                "This screen wants to make a change",
                detail,
                "Allow this once",
            ),
            ScreenQuestion::Link(url) => (
                "This screen wants to open a web page",
                url,
                "Open in my browser",
            ),
        };
        Some(
            v_flex()
                .id("screen-question")
                .test_support()
                .w_full()
                .min_w_0()
                .flex_shrink_0()
                .gap(t.space.compact)
                .p(t.space.small)
                .sovra_surface(Surface::Subtle, cx)
                .child(div().sovra_text(TextRole::Body, cx).child(title))
                .children(detail.lines().map(|text| {
                    div()
                        .min_w_0()
                        .whitespace_normal()
                        .sovra_text(TextRole::Caption, cx)
                        .child(text.to_owned())
                }))
                .child(
                    h_flex()
                        .flex_wrap()
                        .gap(t.space.small)
                        .child(
                            design::primary_button("screen-allow-once", yes, cx).on_click(
                                cx.listener(|shell, _, _, cx| {
                                    shell.answer_screen(true, cx);
                                }),
                            ),
                        )
                        .child(design::button("screen-refuse", "No", cx).on_click(
                            cx.listener(|shell, _, _, cx| shell.answer_screen(false, cx)),
                        )),
                ),
        )
    }

    fn screen_problem(
        &self,
        open: &OpenScreen,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        if open.problems.is_empty() || self.state.is_generating {
            return None;
        }
        let t = design::tokens(cx);
        // The screen wrote what it reports, and this is sent as the person's message.
        let request = format!(
            "{}{}",
            sovra_core::screens::FIX_REQUEST,
            without_shortcuts(&open.problems.join("; "))
        );
        let screen = self.saved_screen(&open.id);
        let of = screen.map_or_else(Pressed::default, |screen| {
            Pressed::Of(screen.source.from_group())
        });
        Some(
            h_flex()
                .id("screen-problem")
                .test_support()
                .w_full()
                .min_w_0()
                .flex_wrap()
                .flex_shrink_0()
                .items_center()
                .gap(t.space.small)
                .p(t.space.small)
                .sovra_surface(Surface::Subtle, cx)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .sovra_text(TextRole::Body, cx)
                        .child("Part of this screen isn't working."),
                )
                .child(
                    design::button("screen-fix", "Ask Sovra to fix it", cx).on_click(cx.listener(
                        move |shell, _, window, cx| {
                            shell.send_words_of(of, &request, window, cx);
                            shell.uncover_chat();
                        },
                    )),
                ),
        )
    }

    fn screen_permission(
        id: &str,
        sources: &[(String, String, ToolAccess)],
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        let t = design::tokens(cx);
        let id = id.to_owned();
        v_flex()
            .id("screen-permission")
            .test_support()
            .w_full()
            .flex_shrink_0()
            .gap(t.space.small)
            .p(t.space.medium)
            .child(
                div()
                    .sovra_text(TextRole::SectionTitle, cx)
                    .child("Let this screen show your information?"),
            )
            .children(sources.iter().map(|(label, service, access)| {
                let note = match access {
                    ToolAccess::Unknown => {
                        " (this service does not say whether asking can change anything)"
                    }
                    ToolAccess::Reads | ToolAccess::Changes => "",
                };
                div()
                    .min_w_0()
                    .whitespace_normal()
                    .sovra_text(TextRole::Body, cx)
                    .child(format!("• {label}, from {service}{note}"))
            }))
            .child(
                div()
                    .min_w_0()
                    .whitespace_normal()
                    .sovra_text(TextRole::Caption, cx)
                    .child("It runs in a sealed box: it can only ask for these, it has no internet access, and anything that makes a change is shown to you first."),
            )
            .child(
                h_flex().child(
                    design::primary_button("screen-allow", "Allow", cx).on_click(cx.listener(
                        move |shell, _, _, cx| shell.start_screen(id.clone(), true, cx),
                    )),
                ),
            )
            .into_any_element()
    }

    fn screen_code(&self, id: &str, cx: &mut Context<Self>) -> gpui_kit::AnyElement {
        let t = design::tokens(cx);
        let parts = self
            .saved_screen(id)
            .and_then(|screen| ScreenSpec::parse(&screen.content).ok())
            .map(|spec| {
                [
                    ("Layout", "html", spec.html),
                    ("Behaviour", "javascript", spec.script),
                    ("Look", "css", spec.css),
                ]
            });
        v_flex()
            .id("screen-source")
            .test_support()
            .size_full()
            .min_w_0()
            .min_h_0()
            .overflow_y_scroll()
            .gap(t.space.small)
            .p(t.space.small)
            .children(
                parts
                    .into_iter()
                    .flatten()
                    .filter(|(_, _, text)| !text.trim().is_empty())
                    .map(|(name, language, text)| {
                        v_flex()
                            .w_full()
                            .min_w_0()
                            .gap(t.space.compact)
                            .child(div().sovra_text(TextRole::Caption, cx).child(name))
                            .child(crate::artifacts_view::coloured_source(language, &text, cx))
                    }),
            )
            .into_any_element()
    }
}

fn line(id: &'static str, text: &str, cx: &gpui_kit::App) -> gpui_kit::AnyElement {
    let t = design::tokens(cx);
    div()
        .id(id)
        .test_support()
        .flex_shrink_0()
        .min_w_0()
        .whitespace_normal()
        .p(t.space.small)
        .sovra_text(TextRole::Body, cx)
        .child(text.to_owned())
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use gpui_kit::component::Root;
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{TestAppContext, px, size};
    use sovra_core::artifacts::{ArtifactDraft, ArtifactKind, ArtifactSource};
    use sovra_core::chat_group::{FromGroup, SeenBy};
    use sovra_core::group::GroupId;

    use super::*;

    /// The page can show what the AI read for it, and so can what it says is wrong.
    #[gpui_kit::test]
    fn what_a_screen_reports_goes_only_where_the_screen_may_go(cx: &mut TestAppContext) {
        let family = FromGroup {
            group: GroupId([1; 32]),
            seen_by: SeenBy::Everyone,
        };
        for mark in [Some(family), None] {
            let (client, _commands, _events) = sovra_runtime::Client::loopback();
            cx.update(|cx| crate::init(client, cx));
            let mut held = None;
            let window = cx.open_window(size(px(1500.), px(900.)), |window, cx| {
                let shell = cx.new(|cx| Shell::new(0, window, cx));
                held = Some(shell.clone());
                Root::new(shell, window, cx)
            });
            let shell = held.expect("the shell was built");
            let draft = ArtifactDraft {
                title: "Boiler".into(),
                kind: ArtifactKind::Screen,
                language: String::new(),
                content: String::new(),
                source: ArtifactSource {
                    from_group: mark.map(Box::new),
                    ..ArtifactSource::default()
                },
            };
            let screen = Artifact::from_draft("boiler".into(), draft, sovra_core::Timestamp(1));
            cx.update_window(window.into(), |_, window, cx| {
                shell.update(cx, |shell, cx| {
                    shell.state.artifacts.artifacts.push(screen);
                    shell.screen.open = Some(OpenScreen {
                        id: "boiler".into(),
                        chat: shell.state.session_id.clone(),
                        request: 1,
                        stage: Stage::Stopped("It stopped.".into()),
                        question: None,
                        changing: None,
                        problems: vec!["silver walnut is not defined".into()],
                        showing: Showing::Screen,
                        confirm_remove: false,
                    });
                    shell.select_tab(NavTab::Chat, cx);
                });
                window.render_frame(cx);
                window.click("screen-fix", cx);
                let message = shell.read(cx).state.messages.last().expect("it is sent");
                assert!(message.text.contains("silver walnut"));
                assert_eq!((message.words_from(), message.typed), (mark, false));
            })
            .expect("the window is open");
        }
    }
}

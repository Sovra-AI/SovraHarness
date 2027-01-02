//! The Code conversation: prompts, streamed replies, one row per tool call with its
//! change or output, approval cards and the todo list.

use std::collections::BTreeSet;

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Selectable as _, Sizable as _,
    button::ButtonVariants as _, h_flex, input::Input, v_flex,
};
use gpui_kit::{
    AnyElement, Context, Focusable as _, InteractiveElement as _, IntoElement, ParentElement as _,
    Role, SharedString, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window,
    div, prelude::FluentBuilder as _,
};
use sovra_core::code::question::{QuestionPrompt, QuestionReply};
use sovra_core::code::{
    CallKind, CallState, CodeAnswer, CodeCall, CodeCommand, CodeEntry, CodeSessionSummary,
    CodeTranscript, DiffLineKind, FileChange, PermissionMode, TodoStatus, plain, readout,
};
use sovra_core::voice::{VoiceActivity, VoiceCommand, VoiceState};

use super::CodeView;
use super::rows::{self, Draw, Looks, RowId};
use crate::design::{self, SovraStyled as _, Surface, TextRole};

/// How many lines of a running command's output show under its row.
const LIVE_OUTPUT_LINES: usize = 3;

fn call_icon(call: &CodeCall) -> IconName {
    match call.state {
        CallState::Asking => IconName::CircleAlert,
        CallState::Running | CallState::Background => IconName::LoaderCircle,
        CallState::Declined | CallState::Refused => IconName::CircleX,
        CallState::Failed => IconName::TriangleAlert,
        CallState::Done => match call.kind {
            CallKind::Look => IconName::Search,
            CallKind::Subagent => IconName::Bot,
            CallKind::Change => IconName::Pencil,
            CallKind::Command => IconName::SquareTerminal,
            CallKind::Todos => IconName::ListChecks,
            CallKind::Service => IconName::Plug,
        },
    }
}

/// A step that still works or waits for an answer.
fn busy(call: &CodeCall) -> bool {
    !call.state.settled()
}

impl CodeView {
    fn message_play_button(
        &self,
        _session_id: &str,
        index: usize,
        text: &str,
        placement: &'static str,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let shell = self.shell.clone();
        let words = text.to_owned();
        crate::voice_view::compact_icon(
            (placement, index),
            IconName::Play,
            "Read aloud",
            "Read this message aloud",
            cx,
        )
        .on_click(cx.listener(move |_, _, window, cx| {
            let shell = shell.clone();
            let words = words.clone();
            // Shell refreshes the active Code view. Wait until this click has
            // released that view before asking Shell to start playback.
            window.defer(cx, move |_, cx| {
                if let Some(shell) = shell.upgrade() {
                    shell.update(cx, |shell, cx| {
                        shell.read_aloud(format!("code-message-{index}"), words, true, cx);
                    });
                }
            });
        }))
    }

    /// Pause, resume and stop for the Code message that is being read.
    fn reading_controls(
        &self,
        index: usize,
        voice: &VoiceState,
        cx: &Context<Self>,
    ) -> Vec<AnyElement> {
        let message_id = format!("code-message-{index}");
        if voice.message_id.as_deref() != Some(message_id.as_str()) {
            return Vec::new();
        }
        let (id, icon, label, command) = match voice.activity {
            VoiceActivity::PreparingSpeech | VoiceActivity::Speaking => (
                "code-pause-message",
                IconName::Pause,
                "Pause reading",
                VoiceCommand::Pause,
            ),
            VoiceActivity::Paused => (
                "code-resume-message",
                IconName::Play,
                "Resume reading",
                VoiceCommand::Resume,
            ),
            VoiceActivity::Idle
            | VoiceActivity::OpeningMicrophone
            | VoiceActivity::AwaitingMicrophonePermission
            | VoiceActivity::Recording
            | VoiceActivity::Transcribing => return Vec::new(),
        };
        vec![
            self.deferred_voice((id, index), icon, label, command, cx),
            self.deferred_voice(
                ("code-stop-message", index),
                IconName::Square,
                "Stop reading",
                VoiceCommand::Stop,
                cx,
            ),
        ]
    }

    fn deferred_voice(
        &self,
        id: impl Into<gpui_kit::ElementId>,
        icon: IconName,
        label: &'static str,
        command: VoiceCommand,
        cx: &Context<Self>,
    ) -> AnyElement {
        let shell = self.shell.clone();
        crate::voice_view::compact_icon(id, icon, label, label, cx)
            .on_click(cx.listener(move |_, _, window, cx| {
                let shell = shell.clone();
                let command = command.clone();
                window.defer(cx, move |_, cx| {
                    if let Some(shell) = shell.upgrade() {
                        shell.update(cx, |shell, cx| shell.voice_command(command, cx));
                    }
                });
            }))
            .into_any_element()
    }

    pub(super) fn transcript(
        &self,
        session: &CodeSessionSummary,
        transcript: Option<&CodeTranscript>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.waiting.borrow_mut().keep(|id| {
            transcript.is_some_and(|transcript| transcript.asking().any(|call| call.call_id == id))
        });
        let t = design::tokens(cx);
        let (known, scroll, page) = (self.rows.clone(), self.scroll.clone(), cx.weak_entity());
        let mut column = v_flex()
            .on_children_prepainted(move |children, window, _| {
                if known.measured(&children, &scroll, window) {
                    rows::another_frame(page.clone(), window);
                }
            })
            .id(rows::CONVERSATION)
            .test_support()
            .w_full()
            .min_w_0()
            .gap(rows::space_between(cx));
        let session_id = session.id.as_str();
        let entries = transcript.map(|t| t.entries.as_slice()).unwrap_or_default();
        let removed = transcript.map_or(0, |t| t.removed_entries);
        let running = transcript.is_some_and(|t| t.running);
        let starts: &[usize] = transcript.map_or(&[], |t| t.request_starts.as_slice());
        let question = self
            .shell
            .upgrade()
            .and_then(|shell| shell.read(cx).state.code.questions.get(session_id).cloned());
        let voice = self
            .shell
            .upgrade()
            .map(|shell| shell.read(cx).voice.state.clone());
        let notice = self
            .shell
            .upgrade()
            .and_then(|shell| crate::voice_view::closed_panel_notice(&shell.read(cx).voice, cx));
        if entries.is_empty() {
            let name = sovra_core::code::board::folder_name(
                session.project.as_deref().unwrap_or(&session.folder),
            );
            let title = format!(
                "What would you like to do in {}?",
                sovra_core::code::visible::visible(name)
            );
            let hint = "Describe a change below, or ask “How does this project work?”";
            return column
                .children(notice)
                .child(
                    v_flex()
                        .w_full()
                        .min_w_0()
                        .py(t.space.large)
                        .gap(t.space.small)
                        .child(
                            div()
                                .id("code-empty-title")
                                .test_support()
                                .role(Role::Heading)
                                .aria_label(title.clone())
                                .whitespace_normal()
                                .sovra_text(TextRole::SectionTitle, cx)
                                .child(title),
                        )
                        .child(
                            div()
                                .id("code-empty-hint")
                                .test_support()
                                .role(Role::Note)
                                .aria_label(hint)
                                .whitespace_normal()
                                .sovra_text(TextRole::Body, cx)
                                .text_color(t.text_secondary)
                                .child(hint),
                        ),
                )
                .into_any_element();
        }
        // The helper's own housekeeping (its skill files, its memory, its tools) folds
        // into one "Getting ready" row; each run of it opens on its own.
        let housekeeping = |entry: &CodeEntry| {
            matches!(entry, CodeEntry::Call(call)
                if plain::housekeeping(call)
                    && question.as_ref().is_none_or(|(open, _)| *open != call.call_id))
        };
        let mut ready_open = false;
        let read_aloud: Option<usize> = voice
            .as_ref()
            .and_then(|voice| voice.message_id.as_deref())
            .and_then(|id| id.strip_prefix("code-message-"))
            .and_then(|index| index.parse().ok());
        self.rows.keep_entries(removed..removed + entries.len());
        let mut pass = self.rows.pass(
            &self.scroll,
            self.pin.on,
            gpui_kit::base::TextSelection::has_selection(window, cx),
            window,
            cx,
        );
        column = column.children(notice.inspect(|_| pass.other()));
        for (position, entry) in entries.iter().enumerate() {
            // Lasting: the oldest entries of a very long conversation are let go, and
            // counting from what is left would give every row a new name each time.
            let index = removed + position;
            // Empty prompts retain turn boundaries for undo without exposing the
            // automatic goal continuation instructions in the conversation.
            if matches!(entry, CodeEntry::Prompt(text) if text.is_empty()) {
                continue;
            }
            if let CodeEntry::Call(call) = entry
                && housekeeping(entry)
            {
                let starts = position == 0 || !housekeeping(&entries[position - 1]);
                if starts {
                    let steps = entries[position..]
                        .iter()
                        .take_while(|entry| housekeeping(entry))
                        .count();
                    let key = format!("ready:{}", call.call_id);
                    ready_open = self.expanded.contains(&key);
                    let looks = Looks::default().with((steps, ready_open)).done();
                    column =
                        column.child(match pass.row(RowId::Ready(key.clone()), looks, false) {
                            Draw::PutAway(row) => row,
                            Draw::Full => Self::getting_ready(key, steps, ready_open, cx),
                        });
                }
                if ready_open {
                    column = column.child(
                        match pass.row(RowId::Entry(index), self.call_looks(call), busy(call)) {
                            Draw::PutAway(row) => row,
                            Draw::Full => self.call_row(session, call, None, window, cx),
                        },
                    );
                }
                continue;
            }
            let last = position + 1 == entries.len();
            let returnable = !running && starts.binary_search(&index).is_ok();
            let looks = match entry {
                CodeEntry::Prompt(text) => Looks::default().with((0, returnable)).text(text),
                CodeEntry::Reply { text, thinking } => Looks::default()
                    .with((1, !running || !last, self.show_thinking))
                    .text(text)
                    .text(if self.show_thinking { thinking } else { "" }),
                CodeEntry::Call(call) => Looks::default().with((2, self.call_looks(call))),
                CodeEntry::Notice { text, error } => Looks::default().with((3, *error)).text(text),
            };
            // What works, asks, is being written or is being read aloud is always
            // drawn: it changes by itself, and a phone may answer it from anywhere.
            let always = last
                || read_aloud == Some(index)
                || matches!(entry, CodeEntry::Call(call)
                    if busy(call) || question.as_ref().is_some_and(|(open, _)| *open == call.call_id));
            if let Draw::PutAway(row) = pass.row(RowId::Entry(index), looks.done(), always) {
                column = column.child(row);
                continue;
            }
            column = column.child(match entry {
                CodeEntry::Prompt(text) => h_flex()
                    .w_full()
                    .min_w_0()
                    .justify_end()
                    .items_center()
                    .flex_wrap()
                    .gap(t.space.compact)
                    .child(self.message_play_button(session_id, index, text, "code-play-message", cx))
                    .children(
                        voice
                            .as_ref()
                            .map(|state| self.reading_controls(index, state, cx))
                            .unwrap_or_default(),
                    )
                    // Every request can be gone back to, as OpenCode reverts a message.
                    .children(returnable.then(|| {
                        let (session_id, entry) = (session_id.to_owned(), index);
                        design::button(("code-fork", entry), "", cx)
                            .ghost()
                            .small()
                            .icon(IconName::Copy)
                            .accessibility_label("Start a new session from before this request")
                            .tooltip("Copies the conversation before this request into a new session, with this request ready to change. Your files stay as they are.")
                            .on_click(cx.listener(move |view, _, _, cx| {
                                view.dispatch(
                                    CodeCommand::Fork {
                                        session_id: session_id.clone(),
                                        entry: Some(entry),
                                    },
                                    cx,
                                );
                            }))
                    }))
                    .children(returnable.then(|| {
                        let (session_id, entry) = (session_id.to_owned(), index);
                        design::button(("code-go-back", entry), "", cx)
                            .ghost()
                            .small()
                            .icon(IconName::Undo2)
                            .accessibility_label("Go back to before this request")
                            .tooltip("Puts the files and the conversation back as they were before this request.")
                            .on_click(cx.listener(move |view, _, _, cx| {
                                view.dispatch(
                                    CodeCommand::RevertToEntry {
                                        session_id: session_id.clone(),
                                        entry,
                                    },
                                    cx,
                                );
                            }))
                    }))
                    .child(
                        div()
                            .id(("code-prompt", index))
                            .test_support()
                            // Phones and screen readers read the conversation through
                            // these, as they do in Chat.
                            .role(Role::Comment)
                            .aria_label(text.clone())
                            .max_w(t.layout.reading_width)
                            .min_w_0()
                            .px(t.space.medium)
                            .py(t.space.small)
                            .whitespace_normal()
                            .sovra_surface(Surface::UserBubble, cx)
                            .sovra_text(TextRole::Body, cx)
                            .child(text.clone()),
                    )
                    .into_any_element(),
                CodeEntry::Reply { text, thinking } => {
                    let mut reply = v_flex().w_full().min_w_0().gap(t.space.small);
                    // Only the last reply can still receive streamed text. Earlier
                    // replies stay readable while the next part of a turn runs.
                    let reply_finished = !running || !last;
                    if self.show_thinking && !thinking.trim().is_empty() {
                        reply = reply.child(
                            div()
                                .w_full()
                                .min_w_0()
                                .pl(t.space.medium)
                                .border_l_2()
                                .border_color(t.chat.thinking_rule)
                                .whitespace_normal()
                                .sovra_text(TextRole::Caption, cx)
                                .text_color(t.text_secondary)
                                .child(thinking.clone()),
                        );
                    }
                    if !text.trim().is_empty() {
                        if reply_finished {
                            reply = reply.child(
                                h_flex()
                                    .w_full()
                                    .min_w_0()
                                    .flex_wrap()
                                    .items_center()
                                    .gap(t.space.compact)
                                    .child(self.message_play_button(
                                        session_id,
                                        index,
                                        text,
                                        "code-play-message",
                                        cx,
                                    ))
                                    .children(
                                        voice
                                            .as_ref()
                                            .map(|state| self.reading_controls(index, state, cx))
                                            .unwrap_or_default(),
                                    ),
                            );
                        }
                        let (state, room) = self.rows.text(index, text, cx);
                        reply = reply.when_some(room, gpui_kit::Styled::min_h);
                        reply = reply.child(
                            div()
                                .id(("code-reply-text", index))
                                .test_support()
                                .role(Role::Article)
                                .aria_label(text.clone())
                                .w_full()
                                .min_w_0()
                                .sovra_text(TextRole::Reading, cx)
                                .child(
                                    gpui_kit::component::text::TextView::new(&state)
                                        .selectable(true)
                                        .scrollable(false),
                                ),
                        );
                        let (saved_text, session) = (text.clone(), session_id.to_owned());
                        reply = reply.child(
                            design::button(("code-save-reply", index), "Save", cx)
                                .ghost()
                                .icon(IconName::Bookmark)
                                .accessibility_label("Save this answer to Saved work")
                                .on_click(cx.listener(move |view, _, _, cx| {
                                    let from_group = view.shell.upgrade().and_then(|shell| {
                                        shell.read(cx).state.code.board.notes_from(&session)
                                    });
                                    let draft = sovra_core::artifacts::draft_from_reply(
                                        &saved_text,
                                        sovra_core::artifacts::ArtifactSource {
                                            author: "Sovra".into(),
                                            from_group: from_group.map(Box::new),
                                            ..Default::default()
                                        },
                                        "Coding answer",
                                    );
                                    if let Err(error) = cx.global::<crate::RuntimeClient>().0.send(
                                        sovra_core::Command::Artifacts(
                                            sovra_core::artifacts::ArtifactCommand::Save(draft),
                                        ),
                                    ) {
                                        view.notice = Some(error.to_string());
                                        cx.notify();
                                    }
                                })),
                        );
                        if reply_finished && text.len() >= 800 {
                            reply = reply.child(self.message_play_button(
                                session_id,
                                index,
                                text,
                                "code-play-message-end",
                                cx,
                            ));
                        }
                    }
                    reply.into_any_element()
                }
                CodeEntry::Call(call) => {
                    let card = question
                        .as_ref()
                        .filter(|(open, _)| *open == call.call_id)
                        .map(|(_, questions)| questions.as_slice());
                    self.call_row(session, call, card, window, cx)
                }
                CodeEntry::Notice { text, error } => {
                    // A conversation saved before a stop was said plainly reads so too.
                    let (text, error) = if *error {
                        plain::turn_end(text)
                    } else {
                        (text.clone(), false)
                    };
                    div()
                    .id(("code-notice", index))
                    .test_support()
                    .w_full()
                    .min_w_0()
                    .whitespace_normal()
                    // A note says how a turn ended; Status is kept for work under way.
                    .role(if error { Role::Alert } else { Role::Note })
                    .aria_label(text.clone())
                    .sovra_text(TextRole::Caption, cx)
                    .text_color(if error {
                        cx.theme().danger
                    } else {
                        t.text_secondary
                    })
                    .child(text)
                    .into_any_element()
                }
            });
        }
        if let Some(transcript) = transcript {
            if !transcript.todos.is_empty() {
                pass.other();
                column = column.child(todos(transcript, cx));
            }
            if transcript.running && transcript.asking().next().is_none() {
                pass.other();
                column = column.child(self.working(session_id, transcript, cx));
            } else if !transcript.running {
                let changes = transcript.changes_this_turn();
                if !changes.is_empty() {
                    let (added, removed) = changes
                        .iter()
                        .fold((0, 0), |(a, r), c| (a + c.added, r + c.removed));
                    let summary = readout::turn_summary(changes.len(), added, removed);
                    pass.other();
                    column = column.child(
                        div()
                            .id("code-turn-summary")
                            .test_support()
                            .role(Role::Note)
                            .aria_label(summary.clone())
                            .sovra_text(TextRole::Caption, cx)
                            .text_color(t.text_secondary)
                            .child(summary),
                    );
                }
            }
        }
        column.into_any_element()
    }

    /// Everything a step's row shows, for [`rows`].
    fn call_looks(&self, call: &CodeCall) -> u64 {
        let changed = call
            .changes()
            .fold((0, 0, 0), |(files, added, removed), change| {
                (files + 1, added + change.added, removed + change.removed)
            });
        Looks::default()
            .with((call.kind, call.state, changed))
            .with(self.expanded.contains(&call.call_id))
            .text(&call.summary)
            .text(call.note.as_deref().unwrap_or_default())
            .text(&call.output)
            .done()
    }

    /// One row for a run of the helper's own housekeeping, which opens to show it.
    fn getting_ready(key: String, steps: usize, open: bool, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let words = match steps {
            1 => format!("{} · 1 step", plain::GETTING_READY),
            steps => format!("{} · {steps} steps", plain::GETTING_READY),
        };
        h_flex()
            .id(SharedString::from(format!("code-getting-ready-{key}")))
            .test_support()
            .role(Role::ListItem)
            .aria_label(words.clone())
            .aria_expanded(open)
            .w_full()
            .min_w_0()
            .gap(t.space.small)
            .items_center()
            .px(t.space.medium)
            .py(t.space.small)
            .sovra_surface(Surface::Subtle, cx)
            .cursor_pointer()
            .child(design::status_icon(IconName::Settings, |icon| {
                icon.small().text_color(t.text_secondary)
            }))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .sovra_text(TextRole::Caption, cx)
                    .text_color(t.text_secondary)
                    .child(words),
            )
            .child(
                Icon::new(if open {
                    IconName::ChevronDown
                } else {
                    IconName::ChevronRight
                })
                .small(),
            )
            .on_click(cx.listener(move |view, _, _, cx| {
                if !view.expanded.remove(&key) {
                    view.expanded.insert(key.clone());
                }
                cx.notify();
            }))
            .into_any_element()
    }

    /// The status while the helper works: what it is doing now, the latest thought or
    /// output line, how long the turn has run and what it has done so far. Replaces a
    /// bare spinner so the person always knows what is happening.
    fn working(
        &self,
        session_id: &str,
        transcript: &CodeTranscript,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let activity = transcript.activity();
        // A long silence is said out loud: "Deciding what to do next… · waiting 42s".
        let headline = match self.waiting_for(session_id) {
            Some(waiting) => format!("{} · {waiting}", activity.headline),
            None => activity.headline.clone(),
        };
        let mut head = h_flex()
            .w_full()
            .min_w_0()
            .gap(t.space.small)
            .items_center()
            .child(design::spinner(Icon::new(IconName::LoaderCircle).small()))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .sovra_text(TextRole::Body, cx)
                    .child(headline.clone()),
            );
        if let Some(elapsed) = self.turn_elapsed(session_id) {
            head = head.child(
                div()
                    .id("code-working-elapsed")
                    .test_support()
                    .role(Role::Timer)
                    .aria_label(elapsed.clone())
                    .flex_shrink_0()
                    .sovra_text(TextRole::Caption, cx)
                    .text_color(t.text_secondary)
                    .child(elapsed),
            );
        }
        let mut card = v_flex()
            .id("code-working")
            .test_support()
            .role(Role::Status)
            .aria_label(headline)
            .w_full()
            .min_w_0()
            .gap(t.space.small)
            .p(t.space.medium)
            .rounded(t.radius.small)
            .sovra_surface(Surface::Subtle, cx)
            .child(head);
        if let Some(detail) = &activity.detail {
            card = card.child(
                div()
                    .id("code-working-detail")
                    .test_support()
                    .aria_label(detail.clone())
                    .w_full()
                    .min_w_0()
                    .whitespace_normal()
                    .font_family(cx.theme().mono_font_family.clone())
                    .sovra_text(TextRole::Caption, cx)
                    .text_color(t.text_secondary)
                    .child(detail.clone()),
            );
        }
        let progress = activity.progress();
        card.child(
            div()
                .id("code-working-progress")
                .test_support()
                .aria_label(progress.clone())
                .w_full()
                .min_w_0()
                .sovra_text(TextRole::Caption, cx)
                .text_color(t.text_secondary)
                .child(progress),
        )
        .into_any_element()
    }

    fn call_row(
        &self,
        session: &CodeSessionSummary,
        call: &CodeCall,
        question: Option<&[QuestionPrompt]>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let session_id = session.id.as_str();
        let asking = call.state == CallState::Asking || question.is_some();
        // A step that waits for an answer, rather than a question.
        let waits = call.state == CallState::Asking && question.is_none();
        let open = asking || self.expanded.contains(&call.call_id);
        // A step leads with plain words; the exact step is one press away. One that
        // waits leads with what will happen and where.
        let words = if waits {
            let project = session.project.as_deref().unwrap_or(&session.folder);
            plain::headline(call, sovra_core::code::board::folder_name(project))
        } else {
            plain::step_words(call)
        };
        let exact_differs = !waits && words != call.summary.trim();
        let has_detail = call.change.is_some() || !call.output.is_empty() || exact_differs;
        let toggle_id = call.call_id.clone();
        let mut header = h_flex()
            .id(("code-call", hash(&call.call_id)))
            .test_support()
            .w_full()
            .min_w_0()
            .gap(t.space.small)
            .items_center()
            // One step of the helper's work: what it is, then its state. A step that
            // has a change or output to show says whether that is open.
            .role(Role::ListItem)
            .aria_label(readout::step_label(call))
            .when(has_detail && !asking, |header| header.aria_expanded(open))
            .child(design::status_icon(call_icon(call), |icon| {
                icon.small().text_color(match call.state {
                    CallState::Failed | CallState::Refused => cx.theme().danger,
                    CallState::Asking => t.accent.amber,
                    _ => t.text_secondary,
                })
            }))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    // While it waits nothing of it is cut off: a short step wraps here,
                    // a long one has its own room below.
                    .map(|name| {
                        if waits {
                            name.whitespace_normal().sovra_text(TextRole::Body, cx)
                        } else {
                            name.truncate().sovra_text(TextRole::Caption, cx)
                        }
                    })
                    .child(words),
            );
        if call.change.is_some() {
            let (added, removed) = call.changes().fold((0, 0), |(added, removed), change| {
                (added + change.added, removed + change.removed)
            });
            header = header
                .child(
                    div()
                        .flex_shrink_0()
                        .sovra_text(TextRole::Caption, cx)
                        .text_color(t.diff.added_text)
                        .child(format!("+{added}")),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .sovra_text(TextRole::Caption, cx)
                        .text_color(t.diff.removed_text)
                        .child(format!("−{removed}")),
                );
        }
        if !asking && call.state != CallState::Done {
            header = header.child(
                div()
                    .flex_shrink_0()
                    .sovra_text(TextRole::Caption, cx)
                    .text_color(t.text_secondary)
                    .child(readout::step_state(call.state)),
            );
        } else if let Some(hint) = call.result_hint() {
            // What a finished look or command came back with, without opening it.
            header = header.child(
                div()
                    .id(SharedString::from(format!(
                        "code-call-hint-{}",
                        call.call_id
                    )))
                    .test_support()
                    .aria_label(hint.clone())
                    .flex_shrink_0()
                    .sovra_text(TextRole::Caption, cx)
                    .text_color(t.text_secondary)
                    .child(hint),
            );
        }
        if has_detail && !asking {
            header = header
                .cursor_pointer()
                .child(
                    Icon::new(if open {
                        IconName::ChevronDown
                    } else {
                        IconName::ChevronRight
                    })
                    .small(),
                )
                .on_click(cx.listener(move |view, _, _, cx| {
                    if !view.expanded.remove(&toggle_id) {
                        view.expanded.insert(toggle_id.clone());
                    }
                    cx.notify();
                }));
        }
        let mut row = v_flex()
            .w_full()
            .min_w_0()
            .gap(t.space.small)
            .px(t.space.medium)
            .py(t.space.small)
            .sovra_surface(
                if asking {
                    Surface::Elevated
                } else {
                    Surface::Subtle
                },
                cx,
            )
            .child(header);
        // A command still running shows its latest lines right here, so a long build
        // or test run is never a silent spinner.
        if call.state == CallState::Running && !open && !call.output.trim().is_empty() {
            let tail: Vec<String> = call
                .output
                .lines()
                .filter(|line| !line.trim().is_empty())
                .rev()
                .take(LIVE_OUTPUT_LINES)
                .map(str::to_owned)
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect();
            let tail = tail.join("\n");
            row = row.child(
                div()
                    .id(SharedString::from(format!(
                        "code-call-live-{}",
                        call.call_id
                    )))
                    .test_support()
                    .role(Role::Terminal)
                    .aria_label(tail.clone())
                    .w_full()
                    .min_w_0()
                    .pl(t.space.large)
                    .font_family(cx.theme().mono_font_family.clone())
                    .sovra_text(TextRole::Caption, cx)
                    .text_color(t.text_secondary)
                    .whitespace_normal()
                    .child(tail),
            );
        }
        if let Some(note) = &call.note {
            row = row.child(
                div()
                    .id(SharedString::from(format!(
                        "code-call-note-{}",
                        call.call_id
                    )))
                    .test_support()
                    .role(Role::Note)
                    .aria_label(note.clone())
                    .w_full()
                    .min_w_0()
                    .whitespace_normal()
                    .sovra_text(TextRole::Caption, cx)
                    .text_color(t.text_secondary)
                    .child(note.clone()),
            );
        }
        if waits {
            row = row.child(self.waiting_details(session_id, call, window, cx));
        }
        if open && !waits {
            if exact_differs {
                // The exact step, as the helper took it.
                row = row.child(
                    div()
                        .id(SharedString::from(format!(
                            "code-call-exact-{}",
                            call.call_id
                        )))
                        .test_support()
                        .w_full()
                        .min_w_0()
                        .whitespace_normal()
                        .font_family(cx.theme().mono_font_family.clone())
                        .sovra_text(TextRole::Caption, cx)
                        .text_color(t.text_secondary)
                        .child(call.summary.clone()),
                );
            }
            if call.more_changes.is_empty()
                && let Some(change) = &call.change
            {
                row = row.child(diff_view(change, &call.call_id, cx));
            } else if call.change.is_some() {
                // A patch: each file under its own name.
                for (index, change) in call.changes().enumerate() {
                    row = row
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .font_family(cx.theme().mono_font_family.clone())
                                .sovra_text(TextRole::Caption, cx)
                                .text_color(t.text_secondary)
                                .child(change.path.clone()),
                        )
                        .child(diff_view(change, &format!("{}#{index}", call.call_id), cx));
                }
            } else if !call.output.is_empty() {
                row = row.child(output_view(
                    &call.output,
                    &call.call_id,
                    &self.logs.of(&call.call_id),
                    cx,
                ));
            }
        }
        if asking {
            row = row.child(match question {
                Some(questions) => self.question_card(session_id, &call.call_id, questions, cx),
                None => self.approval(session_id, session.mode, call, cx),
            });
        }
        row.into_any_element()
    }

    /// The helper's questions. A lone single-choice question is answered by one
    /// click; otherwise options are picked (several where the question allows it)
    /// and sent together. Every question can also take a typed answer. Skip
    /// dismisses the card.
    pub(super) fn question_card(
        &self,
        session_id: &str,
        call_id: &str,
        questions: &[QuestionPrompt],
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let together = answers_together(questions);
        let mut card = v_flex()
            .id("code-question")
            .test_support()
            .w_full()
            .min_w_0()
            .gap(t.space.small);
        for (index, question) in questions.iter().enumerate() {
            let key = (call_id.to_owned(), index);
            let picked = self.picks.get(&key);
            let mut options = h_flex().w_full().min_w_0().flex_wrap().gap(t.space.small);
            for (choice, option) in question.options.iter().enumerate() {
                let (sid, cid, label) = (
                    session_id.to_owned(),
                    call_id.to_owned(),
                    option.label.clone(),
                );
                let multiple = question.multiple;
                let selected = picked.is_some_and(|picks| picks.contains(&choice));
                options = options.child(
                    design::button(
                        format!("code-question-{index}-{choice}"),
                        option.label.clone(),
                        cx,
                    )
                    .selected(selected)
                    .tooltip(option.description.clone())
                    .accessibility_label(readout::option_label(&question.header, &option.label))
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if together {
                            let picks = view.picks.entry((cid.clone(), index)).or_default();
                            if multiple {
                                if !picks.remove(&choice) {
                                    picks.insert(choice);
                                }
                            } else {
                                *picks = BTreeSet::from([choice]);
                                view.typed.remove(&(cid.clone(), index));
                            }
                            cx.notify();
                        } else {
                            view.answer_question(&sid, &cid, vec![vec![label.clone()]], window, cx);
                        }
                    })),
                );
            }
            let (sid, cid, all) = (
                session_id.to_owned(),
                call_id.to_owned(),
                questions.to_vec(),
            );
            options = options.child(
                design::button(
                    format!("code-question-{index}-own"),
                    "Type your own answer",
                    cx,
                )
                .ghost()
                .on_click(cx.listener(move |view, _, window, cx| {
                    let typed = view
                        .typed
                        .get(&(cid.clone(), index))
                        .cloned()
                        .unwrap_or_default();
                    view.open_reply(
                        ReplyBox {
                            session_id: sid.clone(),
                            call_id: cid.clone(),
                            target: ReplyTarget::Question {
                                index,
                                questions: all.clone(),
                            },
                        },
                        &typed,
                        window,
                        cx,
                    );
                })),
            );
            card = card
                .child(
                    div()
                        .sovra_text(TextRole::Caption, cx)
                        .text_color(t.text_secondary)
                        .child(question.header.clone()),
                )
                .child(
                    div()
                        .id(("code-question-text", index))
                        .test_support()
                        // What is asked, read before the answers that follow it.
                        .role(Role::Legend)
                        .aria_label(readout::question_label(
                            &question.header,
                            &question.question,
                        ))
                        .w_full()
                        .min_w_0()
                        .whitespace_normal()
                        .sovra_text(TextRole::Body, cx)
                        .child(question.question.clone()),
                )
                .child(options);
            if let Some(typed) = self.typed.get(&key) {
                card = card.child(
                    div()
                        .w_full()
                        .min_w_0()
                        .whitespace_normal()
                        .sovra_text(TextRole::Caption, cx)
                        .text_color(t.text_secondary)
                        .child(format!("Your answer: {typed}")),
                );
            }
            if self.reply_box.as_ref().is_some_and(|open| {
                open.call_id == call_id
                    && matches!(open.target, ReplyTarget::Question { index: i, .. } if i == index)
            }) {
                card = card.child(self.reply_row(&question.header, cx));
            }
        }
        // Scoped by the call: two waiting cards must not share one button's state.
        let mut footer = h_flex()
            .id(("code-question", hash(call_id)))
            .w_full()
            .min_w_0()
            .flex_wrap()
            .gap(t.space.small);
        if together {
            let answers = self.collected_answers(call_id, questions);
            let ready = answers.iter().all(|answer| !answer.is_empty());
            let (sid, cid) = (session_id.to_owned(), call_id.to_owned());
            footer = footer.child(
                design::primary_button("code-question-send", "Send answers", cx)
                    .disabled(!ready)
                    .on_click(cx.listener(move |view, _, window, cx| {
                        view.answer_question(&sid, &cid, answers.clone(), window, cx);
                    })),
            );
        }
        let (sid, cid) = (session_id.to_owned(), call_id.to_owned());
        card.child(
            footer.child(
                design::button("code-question-skip", "Skip", cx)
                    .ghost()
                    .on_click(cx.listener(move |view, _, window, cx| {
                        view.reply_to_question(
                            &sid,
                            &cid,
                            QuestionReply::Dismissed { note: None },
                            window,
                            cx,
                        );
                    })),
            ),
        )
        .into_any_element()
    }

    /// One answer list per question: the picked options' labels in their order,
    /// then the typed answer.
    fn collected_answers(&self, call_id: &str, questions: &[QuestionPrompt]) -> Vec<Vec<String>> {
        questions
            .iter()
            .enumerate()
            .map(|(index, question)| {
                let key = (call_id.to_owned(), index);
                let mut answer: Vec<String> = self
                    .picks
                    .get(&key)
                    .into_iter()
                    .flatten()
                    .filter_map(|choice| question.options.get(*choice))
                    .map(|option| option.label.clone())
                    .collect();
                answer.extend(self.typed.get(&key).cloned());
                answer
            })
            .collect()
    }

    pub(super) fn answer_question(
        &mut self,
        session_id: &str,
        call_id: &str,
        answers: Vec<Vec<String>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.reply_to_question(
            session_id,
            call_id,
            QuestionReply::Answered(answers),
            window,
            cx,
        );
    }

    /// Sends what the person did with a question card: its answers, or that they
    /// skipped it. On the Cockpit it is held like every other decision there, and
    /// what was picked stays on the card in case it is cancelled.
    fn reply_to_question(
        &mut self,
        session_id: &str,
        call_id: &str,
        reply: QuestionReply,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let command = CodeCommand::AnswerQuestion {
            session_id: session_id.to_owned(),
            call_id: call_id.to_owned(),
            reply,
        };
        if self.page == super::Page::Cockpit {
            self.cockpit_answer_question(command, window, cx);
            return;
        }
        self.forget_card(call_id);
        self.dispatch(command, cx);
    }

    /// Drops what the person picked or typed on a card once it is answered.
    fn forget_card(&mut self, call_id: &str) {
        self.picks.retain(|(call, _), _| call != call_id);
        self.typed.retain(|(call, _), _| call != call_id);
        if self
            .reply_box
            .as_ref()
            .is_some_and(|open| open.call_id == call_id)
        {
            self.reply_box = None;
        }
    }

    /// **Tell it what to do instead**, from a card on the Agents page: opens the agent
    /// with the box under its waiting step ready for the words.
    pub(super) fn instead_from_card(
        &mut self,
        session_id: &str,
        call_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The key the conversation's own More choices reads, so they stand open.
        self.expanded.insert(format!("more:{session_id}:{call_id}"));
        self.open_agent(session_id, cx);
        self.open_reply(
            ReplyBox {
                session_id: session_id.to_owned(),
                call_id: call_id.to_owned(),
                target: ReplyTarget::Instead,
            },
            "",
            window,
            cx,
        );
    }

    fn open_reply(
        &mut self,
        reply_box: ReplyBox,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.reply_box = Some(reply_box);
        self.reply
            .update(cx, |input, cx| input.set_value(text, window, cx));
        self.reply.read(cx).focus_handle(cx).focus(window, cx);
        cx.notify();
    }

    /// The open text box under a card: Enter or Send uses it, Cancel closes it.
    fn reply_row(&self, label: &str, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        h_flex()
            .w_full()
            .min_w_0()
            .flex_wrap()
            .gap(t.space.small)
            .child(
                div().flex_1().min_w(t.layout.filter_width).child(
                    Input::new(&self.reply)
                        .id("code-reply")
                        .aria_label(label.to_owned())
                        .w_full(),
                ),
            )
            .child(
                design::primary_button("code-reply-send", "Send", cx).on_click(cx.listener(
                    |view, _, window, cx| {
                        view.submit_reply(window, cx);
                    },
                )),
            )
            .child(
                design::button("code-reply-cancel", "Cancel", cx)
                    .ghost()
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.reply_box = None;
                        cx.notify();
                    })),
            )
            .into_any_element()
    }

    /// Uses what was typed in the open box: tells the helper what to do instead, or
    /// answers (or keeps the answer for) its question.
    pub(super) fn submit_reply(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.reply.read(cx).value().trim().to_owned();
        let Some(open) = self.reply_box.take() else {
            return;
        };
        if text.is_empty() {
            self.reply_box = Some(open);
            return;
        }
        self.reply
            .update(cx, |input, cx| input.set_value("", window, cx));
        match open.target {
            ReplyTarget::Instead => {
                self.dispatch(
                    CodeCommand::Answer {
                        session_id: open.session_id,
                        call_id: open.call_id,
                        answer: CodeAnswer::Instead(text),
                    },
                    cx,
                );
            }
            ReplyTarget::Question { index, questions } => {
                self.typed.insert((open.call_id.clone(), index), text);
                if !answers_together(&questions) {
                    let answers = self.collected_answers(&open.call_id, &questions);
                    self.answer_question(&open.session_id, &open.call_id, answers, window, cx);
                }
            }
        }
        cx.notify();
    }

    fn approval(
        &self,
        session_id: &str,
        mode: PermissionMode,
        call: &CodeCall,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let answer =
            |view: &mut Self, answer, session_id: &str, call_id: &str, cx: &mut Context<Self>| {
                view.forget_card(call_id);
                view.dispatch(
                    CodeCommand::Answer {
                        session_id: session_id.to_owned(),
                        call_id: call_id.to_owned(),
                        answer,
                    },
                    cx,
                );
            };
        // The same two answers lead wherever a step waits; the rest sit under More
        // choices, each with a line on what it does. Scoped by the call: two waiting
        // cards must not share one button's state.
        let mut buttons = h_flex()
            .id(("code-approval", hash(&call.call_id)))
            .w_full()
            .min_w_0()
            .flex_wrap()
            .gap(t.space.small);
        let (sid, cid) = (session_id.to_owned(), call.call_id.clone());
        buttons = buttons.child(
            design::primary_button("code-allow", plain::ALLOW.label, cx)
                .tooltip(plain::ALLOW.explains)
                .accessibility_label(format!("Allow: {}", call.summary))
                .on_click(cx.listener(move |view, _, _, cx| {
                    answer(view, CodeAnswer::Allow, &sid, &cid, cx);
                })),
        );
        let (sid, cid) = (session_id.to_owned(), call.call_id.clone());
        buttons = buttons.child(
            design::button("code-decline", plain::DONT_ALLOW.label, cx)
                .tooltip(plain::DONT_ALLOW.explains)
                // Paired clients identify this action by its original accessible name.
                .accessibility_label("Decline")
                .on_click(cx.listener(move |view, _, _, cx| {
                    answer(view, CodeAnswer::Decline, &sid, &cid, cx);
                })),
        );
        let more_key = format!("more:{session_id}:{}", call.call_id);
        let more_open = self.expanded.contains(&more_key);
        buttons = buttons.child(
            design::button(
                "code-more-choices",
                if more_open {
                    plain::FEWER_CHOICES
                } else {
                    plain::MORE_CHOICES
                },
                cx,
            )
            .ghost()
            .icon(if more_open {
                IconName::ChevronDown
            } else {
                IconName::ChevronRight
            })
            .on_click(cx.listener(move |view, _, _, cx| {
                if !view.expanded.remove(&more_key) {
                    view.expanded.insert(more_key.clone());
                }
                cx.notify();
            })),
        );
        let mut more = v_flex().w_full().min_w_0().gap(t.space.small);
        if more_open {
            let choice = |button: gpui_kit::component::button::Button,
                          explains: &'static str,
                          cx: &mut Context<Self>| {
                h_flex()
                    .w_full()
                    .min_w_0()
                    .flex_wrap()
                    .items_center()
                    .gap(t.space.small)
                    .child(button)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .whitespace_normal()
                            .sovra_text(TextRole::Caption, cx)
                            .text_color(t.text_secondary)
                            .child(explains),
                    )
            };
            let (sid, cid) = (session_id.to_owned(), call.call_id.clone());
            more = more.child(choice(
                design::button("code-allow-always", plain::ALWAYS_ALLOW.label, cx)
                    .accessibility_label(format!("Always allow: {}", call.summary))
                    .on_click(cx.listener(move |view, _, _, cx| {
                        answer(view, CodeAnswer::AllowAlways, &sid, &cid, cx);
                    })),
                plain::ALWAYS_ALLOW.explains,
                cx,
            ));
            if call.kind == CallKind::Change && mode == PermissionMode::Manual {
                let (sid, cid) = (session_id.to_owned(), call.call_id.clone());
                more = more.child(choice(
                    design::button("code-allow-edits", plain::ALLOW_ALL_EDITS.label, cx).on_click(
                        cx.listener(move |view, _, _, cx| {
                            answer(view, CodeAnswer::AllowEdits, &sid, &cid, cx);
                        }),
                    ),
                    plain::ALLOW_ALL_EDITS.explains,
                    cx,
                ));
            }
            let (sid, cid) = (session_id.to_owned(), call.call_id.clone());
            more = more.child(choice(
                design::button("code-instead", plain::INSTEAD.label, cx).on_click(cx.listener(
                    move |view, _, window, cx| {
                        view.open_reply(
                            ReplyBox {
                                session_id: sid.clone(),
                                call_id: cid.clone(),
                                target: ReplyTarget::Instead,
                            },
                            "",
                            window,
                            cx,
                        );
                    },
                )),
                plain::INSTEAD.explains,
                cx,
            ));
        }
        let open = self.reply_box.as_ref().is_some_and(|open| {
            open.call_id == call.call_id && matches!(open.target, ReplyTarget::Instead)
        });
        let mut card = v_flex()
            .w_full()
            .min_w_0()
            .gap(t.space.small)
            .child(buttons)
            .child(more);
        if open {
            card = card.child(self.reply_row("What should the helper do instead?", cx));
        }
        card.into_any_element()
    }
}

/// The text box under a waiting card: which card, and what the text answers.
pub(super) struct ReplyBox {
    session_id: String,
    call_id: String,
    target: ReplyTarget,
}

enum ReplyTarget {
    /// Decline the step and tell the helper what to do instead.
    Instead,
    /// A typed answer to one question of a card.
    Question {
        index: usize,
        questions: Vec<QuestionPrompt>,
    },
}

/// Whether a card's answers are picked first and sent together, rather than one
/// click answering it.
fn answers_together(questions: &[QuestionPrompt]) -> bool {
    questions.len() > 1 || questions.iter().any(|question| question.multiple)
}

/// A stable small number for an element id from a call id.
fn hash(text: &str) -> usize {
    text.bytes()
        .fold(5381usize, |h, b| h.wrapping_mul(33) ^ usize::from(b))
}

/// A change as a card in the conversation: the rows, capped so the card scrolls.
/// Keyed by the call, so two edits of one file keep separate scroll positions.
pub(super) fn diff_view(
    change: &FileChange,
    call_id: &str,
    cx: &mut Context<CodeView>,
) -> AnyElement {
    let t = design::tokens(cx);
    div()
        .id(("code-diff", hash(call_id)))
        .test_support()
        .role(Role::Figure)
        .aria_label(readout::change_text(change))
        .w_full()
        .min_w_0()
        .max_h(t.diff.max_height)
        .overflow_y_scroll()
        .rounded(t.radius.small)
        .bg(t.code_background)
        .py(t.space.compact)
        .font_family(cx.theme().mono_font_family.clone())
        .text_size(cx.theme().mono_font_size)
        .child(diff_rows(change, cx))
        .into_any_element()
}

/// The rows of a change, one per line, the way a code review shows them; the caller
/// decides how tall they may be.
pub(super) fn diff_rows(change: &FileChange, cx: &mut Context<CodeView>) -> AnyElement {
    let t = design::tokens(cx);
    let mut lines = v_flex().w_full().min_w_0();
    for line in &change.lines {
        let marker = readout::change_mark(line.kind).to_string();
        let (background, color) = match line.kind {
            DiffLineKind::Added => (Some(t.diff.added_background), t.diff.added_text),
            DiffLineKind::Removed => (Some(t.diff.removed_background), t.diff.removed_text),
            DiffLineKind::Context => (None, cx.theme().foreground),
            DiffLineKind::Gap => (None, t.text_secondary),
        };
        let mut row = h_flex()
            .w_full()
            .min_w_0()
            .gap(t.space.small)
            .px(t.space.small)
            .child(div().flex_shrink_0().text_color(color).child(marker))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .whitespace_normal()
                    .text_color(color)
                    .child(line.text.clone()),
            );
        if let Some(background) = background {
            row = row.bg(background);
        }
        lines = lines.child(row);
    }
    if change.truncated {
        lines = lines.child(
            div()
                .px(t.space.small)
                .text_color(t.text_secondary)
                .child(readout::CHANGE_CUT),
        );
    }
    lines.into_any_element()
}

/// Keyed by the call, not by the text: the scroll position inside a running
/// command's output must survive each new line. It stays on the newest line,
/// as a terminal does, unless the reader scrolled up inside the box.
fn output_view(
    output: &str,
    call_id: &str,
    log: &crate::follow_end::EndScroll,
    cx: &mut Context<CodeView>,
) -> AnyElement {
    let t = design::tokens(cx);
    log.attach(
        div()
            .id(("code-output", hash(call_id)))
            .test_support()
            .role(Role::Terminal)
            .aria_label(output.to_owned()),
        cx,
    )
    .w_full()
    .min_w_0()
    .max_h(t.diff.max_height)
    .overflow_y_scroll()
    .rounded(t.radius.small)
    .bg(t.code_background)
    .p(t.space.small)
    .whitespace_normal()
    .font_family(cx.theme().mono_font_family.clone())
    .text_size(cx.theme().mono_font_size)
    .child(output.to_owned())
    .into_any_element()
}

fn todos(transcript: &CodeTranscript, cx: &mut Context<CodeView>) -> AnyElement {
    let t = design::tokens(cx);
    let mut list = v_flex()
        .id("code-todos")
        .test_support()
        .role(Role::List)
        .aria_label(readout::PLAN)
        .w_full()
        .min_w_0()
        .gap(t.space.compact)
        .px(t.space.medium)
        .py(t.space.small)
        .sovra_surface(Surface::Subtle, cx)
        .child(div().sovra_text(TextRole::Caption, cx).child(readout::PLAN));
    for (index, item) in transcript.todos.iter().enumerate() {
        let (icon, color) = match item.status {
            TodoStatus::Completed => (IconName::CircleCheck, t.accent.green),
            TodoStatus::InProgress => (IconName::LoaderCircle, t.accent.violet),
            TodoStatus::Pending => (IconName::Circle, t.text_secondary),
            TodoStatus::Cancelled => (IconName::CircleX, t.text_secondary),
        };
        list = list.child(
            h_flex()
                .id(("code-todo", index))
                .test_support()
                .role(Role::ListItem)
                .aria_label(readout::plan_label(item))
                .w_full()
                .min_w_0()
                .gap(t.space.small)
                .child(design::status_icon(icon, |icon| {
                    icon.small().text_color(color)
                }))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .whitespace_normal()
                        .sovra_text(TextRole::Caption, cx)
                        .when(
                            item.status == TodoStatus::Cancelled,
                            gpui_kit::Styled::line_through,
                        )
                        .child(item.content.clone()),
                ),
        );
    }
    list.into_any_element()
}

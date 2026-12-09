//! The Code conversation: prompts, streamed replies, one row per tool call with its
//! change or output, approval cards and the todo list.

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Icon, Sizable as _, button::ButtonVariants as _, h_flex, v_flex,
};
use gpui_kit::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, Role,
    SharedString, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, div,
    prelude::FluentBuilder as _,
};
use sovra_core::code::question::{QuestionPrompt, QuestionReply};
use sovra_core::code::{
    CallKind, CallState, CodeAnswer, CodeCall, CodeCommand, CodeEntry, CodeTranscript,
    DiffLineKind, FileChange, PermissionMode, TodoStatus, readout,
};

use super::CodeView;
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
            CallKind::Change => IconName::Pencil,
            CallKind::Command => IconName::SquareTerminal,
            CallKind::Todos => IconName::ListChecks,
            CallKind::Service => IconName::Plug,
        },
    }
}

impl CodeView {
    pub(super) fn transcript(
        &self,
        session_id: &str,
        mode: PermissionMode,
        transcript: Option<&CodeTranscript>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let mut column = v_flex()
            .id("code-transcript")
            .test_support()
            .w_full()
            .min_w_0()
            .gap(t.space.medium);
        let entries = transcript.map(|t| t.entries.as_slice()).unwrap_or_default();
        let question = self
            .shell
            .upgrade()
            .and_then(|shell| shell.read(cx).state.code.questions.get(session_id).cloned());
        if entries.is_empty() {
            return column.into_any_element();
        }
        for (index, entry) in entries.iter().enumerate() {
            // Empty prompts retain turn boundaries for undo without exposing the
            // automatic goal continuation instructions in the conversation.
            if matches!(entry, CodeEntry::Prompt(text) if text.is_empty()) {
                continue;
            }
            column = column.child(match entry {
                CodeEntry::Prompt(text) => h_flex()
                    .w_full()
                    .min_w_0()
                    .justify_end()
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
                                    gpui_kit::component::text::TextView::markdown(
                                        ("code-reply", index),
                                        text.clone(),
                                    )
                                    .selectable(true)
                                    .scrollable(false),
                                ),
                        );
                        let saved_text = text.clone();
                        reply = reply.child(
                            design::button(("code-save-reply", index), "Save", cx)
                                .ghost()
                                .icon(IconName::Bookmark)
                                .accessibility_label("Save this answer to Saved work")
                                .on_click(cx.listener(move |view, _, _, cx| {
                                    let draft = sovra_core::artifacts::draft_from_reply(
                                        &saved_text,
                                        sovra_core::artifacts::ArtifactSource {
                                            author: "Sovra".into(),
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
                    }
                    reply.into_any_element()
                }
                CodeEntry::Call(call) => {
                    let card = question
                        .as_ref()
                        .filter(|(open, _)| *open == call.call_id)
                        .map(|(_, questions)| questions.as_slice());
                    self.call_row(session_id, mode, call, card, cx)
                }
                CodeEntry::Notice { text, error } => div()
                    .id(("code-notice", index))
                    .test_support()
                    .w_full()
                    .min_w_0()
                    .whitespace_normal()
                    // A note says how a turn ended; Status is kept for work under way.
                    .role(if *error { Role::Alert } else { Role::Note })
                    .aria_label(text.clone())
                    .sovra_text(TextRole::Caption, cx)
                    .text_color(if *error {
                        cx.theme().danger
                    } else {
                        t.text_secondary
                    })
                    .child(text.clone())
                    .into_any_element(),
            });
        }
        if let Some(transcript) = transcript {
            if !transcript.todos.is_empty() {
                column = column.child(todos(transcript, cx));
            }
            if transcript.running && transcript.asking().next().is_none() {
                column = column.child(self.working(session_id, transcript, cx));
            } else if !transcript.running {
                let changes = transcript.changes_this_turn();
                if !changes.is_empty() {
                    let (added, removed) = changes
                        .iter()
                        .fold((0, 0), |(a, r), c| (a + c.added, r + c.removed));
                    let summary = readout::turn_summary(changes.len(), added, removed);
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
        session_id: &str,
        mode: PermissionMode,
        call: &CodeCall,
        question: Option<&[QuestionPrompt]>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let asking = call.state == CallState::Asking || question.is_some();
        let open = asking || self.expanded.contains(&call.call_id);
        let has_detail = call.change.is_some() || !call.output.is_empty();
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
                    .truncate()
                    .font_family(cx.theme().mono_font_family.clone())
                    .sovra_text(TextRole::Caption, cx)
                    .child(call.summary.clone()),
            );
        if let Some(change) = &call.change {
            header = header
                .child(
                    div()
                        .flex_shrink_0()
                        .sovra_text(TextRole::Caption, cx)
                        .text_color(t.diff.added_text)
                        .child(format!("+{}", change.added)),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .sovra_text(TextRole::Caption, cx)
                        .text_color(t.diff.removed_text)
                        .child(format!("−{}", change.removed)),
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
        if open {
            if let Some(change) = &call.change {
                row = row.child(diff_view(change, &call.call_id, cx));
            } else if !call.output.is_empty() {
                row = row.child(output_view(&call.output, &call.call_id, cx));
            }
        }
        if asking {
            row = row.child(match question {
                Some(questions) => Self::question_card(session_id, &call.call_id, questions, cx),
                None => Self::approval(session_id, mode, call, cx),
            });
        }
        row.into_any_element()
    }

    /// The helper's questions. Each option answers its question at once; Skip
    /// dismisses the card. Typed and multi-select answers come with the full card.
    fn question_card(
        session_id: &str,
        call_id: &str,
        questions: &[QuestionPrompt],
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let reply =
            |view: &mut Self, session_id: &str, call_id: &str, reply, cx: &mut Context<Self>| {
                view.dispatch(
                    CodeCommand::AnswerQuestion {
                        session_id: session_id.to_owned(),
                        call_id: call_id.to_owned(),
                        reply,
                    },
                    cx,
                );
            };
        let mut card = v_flex()
            .id("code-question")
            .test_support()
            .w_full()
            .min_w_0()
            .gap(t.space.small);
        for (index, question) in questions.iter().enumerate() {
            let mut options = h_flex().w_full().min_w_0().flex_wrap().gap(t.space.small);
            for (choice, option) in question.options.iter().enumerate() {
                let (sid, cid, label) = (
                    session_id.to_owned(),
                    call_id.to_owned(),
                    option.label.clone(),
                );
                let count = questions.len();
                options = options.child(
                    design::button(
                        format!("code-question-{index}-{choice}"),
                        option.label.clone(),
                        cx,
                    )
                    .tooltip(option.description.clone())
                    .accessibility_label(readout::option_label(&question.header, &option.label))
                    .on_click(cx.listener(move |view, _, _, cx| {
                        let mut answers = vec![Vec::new(); count];
                        answers[index] = vec![label.clone()];
                        reply(view, &sid, &cid, QuestionReply::Answered(answers), cx);
                    })),
                );
            }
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
        }
        let (sid, cid) = (session_id.to_owned(), call_id.to_owned());
        // Scoped by the call: two waiting cards must not share one button's state.
        card.child(
            h_flex().id(("code-question", hash(call_id))).child(
                design::button("code-question-skip", "Skip", cx)
                    .ghost()
                    .on_click(cx.listener(move |view, _, _, cx| {
                        reply(
                            view,
                            &sid,
                            &cid,
                            QuestionReply::Dismissed { note: None },
                            cx,
                        );
                    })),
            ),
        )
        .into_any_element()
    }

    fn approval(
        session_id: &str,
        mode: PermissionMode,
        call: &CodeCall,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let answer =
            |view: &mut Self, answer, session_id: &str, call_id: &str, cx: &mut Context<Self>| {
                view.dispatch(
                    CodeCommand::Answer {
                        session_id: session_id.to_owned(),
                        call_id: call_id.to_owned(),
                        answer,
                    },
                    cx,
                );
            };
        // Scoped by the call: two waiting cards must not share one button's state.
        let mut buttons = h_flex()
            .id(("code-approval", hash(&call.call_id)))
            .w_full()
            .min_w_0()
            .flex_wrap()
            .gap(t.space.small);
        let (sid, cid) = (session_id.to_owned(), call.call_id.clone());
        buttons = buttons.child(
            design::primary_button("code-allow", "Allow", cx)
                .accessibility_label(format!("Allow: {}", call.summary))
                .on_click(cx.listener(move |view, _, _, cx| {
                    answer(view, CodeAnswer::Allow, &sid, &cid, cx);
                })),
        );
        if call.kind == CallKind::Change && mode == PermissionMode::Manual {
            let (sid, cid) = (session_id.to_owned(), call.call_id.clone());
            buttons = buttons.child(
                design::button("code-allow-edits", "Allow all edits", cx)
                    .tooltip("Allow this and future file edits in this session without asking. Commands still ask.")
                    .on_click(cx.listener(move |view, _, _, cx| {
                        answer(view, CodeAnswer::AllowEdits, &sid, &cid, cx);
                    })),
            );
        }
        let (sid, cid) = (session_id.to_owned(), call.call_id.clone());
        buttons
            .child(
                design::button("code-decline", "Decline", cx)
                    .ghost()
                    .on_click(cx.listener(move |view, _, _, cx| {
                        answer(view, CodeAnswer::Decline, &sid, &cid, cx);
                    })),
            )
            .into_any_element()
    }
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
/// command's output must survive each new line.
fn output_view(output: &str, call_id: &str, cx: &mut Context<CodeView>) -> AnyElement {
    let t = design::tokens(cx);
    div()
        .id(("code-output", hash(call_id)))
        .test_support()
        .role(Role::Terminal)
        .aria_label(output.to_owned())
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

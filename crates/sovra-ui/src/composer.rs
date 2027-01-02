//! Multiline native chat input: the drawing's glass pill (`design::message_pill_growing`)
//! with the chip that says who answers inside it at the left, a round send
//! button and a distinct stop button.
//! Enter sends, Shift+Enter adds a line, Stop cancels.

use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, IconName, Selectable as _, Sizable as _,
    button::ButtonVariants as _,
    h_flex,
    input::{Input, InputEvent, InputState, Textarea},
    popover::Popover,
    v_flex,
};
use gpui_kit::{
    AnyElement, App, AppContext as _, ClipboardEntry, Context, Entity, ExternalPaths,
    Focusable as _, FontWeight, InteractiveElement as _, IntoElement, KeyDownEvent, MouseButton,
    ParentElement as _, Role, ScrollHandle, StatefulInteractiveElement as _, Styled as _,
    Subscription, TestSupportExt as _, Window, div, prelude::FluentBuilder as _,
};
use sovra_core::ai_tiers::ThinkingLevel;
use sovra_core::code::readout;
use sovra_core::files::{AttachmentState, MAX_ATTACHMENTS};
use sovra_core::models::ChromeKey;

use crate::design::{self, SovraStyled as _, Surface, TextRole};
use crate::shell::Shell;

pub(crate) fn render_composer(shell: &Shell, cx: &mut Context<Shell>) -> impl IntoElement + use<> {
    let model_controls = chat_model_controls(shell, cx);
    let Shell {
        state,
        composer_input,
        chat,
        ..
    } = shell;
    let t = design::tokens(cx);
    let c = &t.chat;
    let files = state.file_drafts.get(&state.session_id);
    let has_files = files.is_some_and(|draft| !draft.files.is_empty());
    let files_ready = files.is_none_or(|draft| draft.ready().is_some());
    let has_draft = !composer_input.read(cx).value().trim().is_empty() || has_files;
    let can_send = has_draft && files_ready && !(has_files && state.is_generating);
    let generating = state.is_generating;
    let draft = composer_input.read(cx).value();
    // Input change events reset menu notices. Keep the hint for as long
    // as the prepared project draft is still waiting for its first word.
    let hint = if state.chat_project().is_some() {
        match draft.as_ref() {
            "Add note: " => Some(
                "Write your note and press Enter to save it. To give it a title, try “Add note Budget: Keep delivery under 500”.",
            ),
            "Create meeting: " => {
                Some("Type a meeting name and press Enter. You can add notes afterwards.")
            }
            "Create board: " => Some("Write the name of the new board and press Enter."),
            "Add a task to " => {
                Some("What do you need to do? You can include a time, like tomorrow at 9am.")
            }
            _ => None,
        }
    } else {
        None
    };
    let leading = crate::widgets::skill_pill::leading_skill(&shell.skills, &draft);
    let skill_placeholder = leading
        .as_ref()
        .filter(|(_, range)| draft[range.end..].trim().is_empty())
        .and_then(|(skill, _)| skill.placeholder());
    let for_a_skill = leading.is_some();
    let selected_skill = leading.map(|(skill, range)| {
        let title = if state.chat_project().is_some()
            && skill.builtin
            && draft[range.clone()].eq_ignore_ascii_case("/agents")
        {
            "Project agents".to_string()
        } else {
            skill.title.clone()
        };
        (range, title, crate::skill_library::skill_icon(skill))
    });
    // A short window gives this padding to the conversation. The review
    // actions have to fit in that pane, and the message box was taking it.
    let short = shell.short_window;
    let asking = shell.unsent_question(cx);
    let about_one = !has_files && !for_a_skill && shell.workflow_beside(cx).is_some();
    // One question at a time in a short window: what was typed and not sent goes first.
    let offer = (!short || asking.is_none())
        .then(|| crate::chat_group::notice(shell, cx))
        .flatten();
    // The chip that says who answers stands in the box, as in the drawing,
    // while the box has a whole bubble's width. In a narrower pane, at a large
    // text size (the room is counted in rems) or in a short window it goes
    // back above the box, so the words keep their room beside the buttons.
    let chip_inside = !short
        && (chat.composer_room == 0 || f32::from(chat.composer_room) >= t.cockpit.bubble_width.0);
    let mut bar = design::message_pill_growing("sovra-composer-bar", chat.composer_focused, cx)
        .drag_over::<ExternalPaths>(|style, _, _, cx| {
            style
                .bg(cx.theme().tokens.drop_target)
                .border_color(design::tokens(cx).chat.composer_focus_border)
        })
        .on_drop(cx.listener(|shell, paths: &ExternalPaths, _, cx| {
            shell.add_files(
                paths
                    .paths()
                    .iter()
                    .take(MAX_ATTACHMENTS + 1)
                    .cloned()
                    .collect(),
                cx,
            );
        }))
        // A short window gives the pill's own padding to the conversation.
        .when(short, |bar| bar.py(t.space.hair).min_h(c.send_size));
    if design::is_rtl(cx) {
        bar = bar.flex_row_reverse();
    }
    let send = design::send_button("composer-send-btn", can_send, cx)
        .accessibility_label(if generating {
            design::chrome(cx, ChromeKey::ChatQueue)
        } else {
            design::chrome(cx, ChromeKey::ChatSend)
        })
        .on_click(cx.listener(|shell, _, window, cx| shell.submit_composer(window, cx)));
    // A short window has room for one line above the box. The question waits, and
    // which workflow the message is about has to be seen before it is sent.
    let (chip_in_box, chip_above) = if chip_inside {
        (Some(model_controls), None)
    } else if !short || asking.is_none() && !about_one && offer.is_none() {
        (None, Some(model_controls))
    } else {
        (None, None)
    };
    v_flex()
        .id("sovra-composer-container")
        .test_support()
        .relative()
        .w_full()
        .flex_shrink_0()
        .pt(if short {
            t.space.compact
        } else {
            t.space.small
        })
        .gap(if short { t.space.hair } else { t.space.compact })
        // Measures the column, for where the chip stands.
        .child(design::room_probe(cx, |shell: &mut Shell| {
            &mut shell.chat.composer_room
        }))
        .capture_key_down(cx.listener(Shell::skill_key))
        .capture_action(cx.listener(
            |shell, _: &gpui_kit::component::input::IndentInline, window, cx| {
                shell.skill_navigation("tab", window, cx);
            },
        ))
        .capture_action(cx.listener(
            |shell, _: &gpui_kit::component::input::MoveUp, window, cx| {
                shell.skill_navigation("up", window, cx);
            },
        ))
        .capture_action(cx.listener(
            |shell, _: &gpui_kit::component::input::MoveDown, window, cx| {
                shell.skill_navigation("down", window, cx);
            },
        ))
        .capture_action(cx.listener(
            |shell, _: &gpui_kit::component::input::Escape, window, cx| {
                shell.skill_navigation("escape", window, cx);
            },
        ))
        .capture_action(cx.listener(
            |shell, action: &gpui_kit::component::input::Enter, window, cx| {
                if action.shift || action.secondary {
                    cx.propagate();
                } else {
                    shell.skill_navigation("enter", window, cx);
                }
            },
        ))
        .children(crate::voice_view::closed_panel_notice(&shell.voice, cx))
        .children(
            (!state.messages.is_empty() && crate::chat_view::needs_setup(state))
                .then(|| match &state.setup_stage {
                    sovra_core::models::SetupStage::NeedsModelKey {
                        connection_name, ..
                    } => Some(
                        design::button(
                            "chat-add-provider-key",
                            format!("Add {connection_name} API key"),
                            cx,
                        )
                        .on_click(cx.listener(|shell, _, window, cx| {
                            shell.handle_llm_setup_action("selected-key", window, cx);
                        })),
                    ),
                    sovra_core::models::SetupStage::NeedsConnection => Some(
                        design::button("chat-provider-keys", "Set up an API key", cx).on_click(
                            cx.listener(|shell, _, window, cx| {
                                shell.handle_llm_setup_action("provider-keys", window, cx);
                            }),
                        ),
                    ),
                    _ => None,
                })
                .flatten(),
        )
        // The AI that answers, when it is not in the box, and the group this chat uses.
        .children(choices(
            chip_above.map(IntoElement::into_any_element),
            crate::chat_group::chip(shell, cx),
            short,
            cx,
        ))
        .children(shell.skill_menu.notice.as_deref().or(hint).map(|notice| {
            div()
                .id("skill-command-notice")
                .test_support()
                // Announced, and readable over remote control ("Usage: /table …").
                .role(Role::Alert)
                .aria_label(notice.to_owned())
                .sovra_text(TextRole::Small, cx)
                .child(design::text_with_slash_pills("skill-notice", notice, cx))
        }))
        .children(asking)
        .children(offer)
        .children(crate::projects_view::composer_strip(shell, cx))
        .children(
            (!has_files)
                .then(|| crate::workflow_panel::about_strip(shell, for_a_skill, cx))
                .flatten(),
        )
        .children((!state.queued_prompts.is_empty()).then(|| {
            // The drawing's line above the box: what waits in medium weight,
            // then what to do about it in the quiet colour.
            let (lead, rest) = match state.queued_prompts.len() {
                1 => (
                    "1 message waiting to send.".to_owned(),
                    "Stop puts it back in the box.",
                ),
                count => (
                    format!("{count} messages waiting to send."),
                    "Stop puts them back in the box.",
                ),
            };
            h_flex()
                .id("composer-queue-strip")
                .w_full()
                .min_w_0()
                .flex_wrap()
                .gap_x(t.space.compact)
                .sovra_text(TextRole::Small, cx)
                .text_color(cx.theme().muted_foreground)
                .child(
                    div()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(t.text_secondary)
                        .child(lead),
                )
                .child(div().min_w_0().child(rest))
        }))
        .children(files.filter(|draft| !draft.files.is_empty()).map(|draft| {
            h_flex()
                .id("attachment-draft-strip")
                .test_support()
                .w_full()
                .gap(t.space.small)
                .overflow_x_scroll()
                .children(draft.files.iter().enumerate().map(|(index, file)| {
                    let id = file.id().to_owned();
                    let name = file.name().to_owned();
                    let details = match file {
                        AttachmentState::Ready(file) => {
                            crate::widgets::attachments::file_card(file, cx).into_any_element()
                        }
                        AttachmentState::Preparing { .. } | AttachmentState::Failed { .. } => {
                            v_flex()
                                .min_w_0()
                                .gap(t.space.compact)
                                .child(
                                    div()
                                        .sovra_text(TextRole::Body, cx)
                                        .text_ellipsis()
                                        .child(name.clone()),
                                )
                                .child(
                                    div()
                                        .sovra_text(TextRole::Caption, cx)
                                        .text_color(t.text_secondary)
                                        .child(
                                            if matches!(file, AttachmentState::Preparing { .. }) {
                                                "Getting ready…"
                                            } else {
                                                "Couldn't read this file"
                                            },
                                        ),
                                )
                                .into_any_element()
                        }
                    };
                    h_flex()
                        .w(t.layout.attachment_width)
                        .flex_shrink_0()
                        .items_center()
                        .gap(t.space.small)
                        .p(t.space.small)
                        .sovra_surface(Surface::Subtle, cx)
                        .child(div().flex_1().min_w_0().child(details))
                        .child(
                            design::button(("remove-attachment", index), "", cx)
                                .ghost()
                                .icon(IconName::Close)
                                .accessibility_label(format!("Remove {name}"))
                                .on_click(cx.listener(move |shell, _, _, cx| {
                                    shell.remove_attachment(&id, cx);
                                })),
                        )
                }))
        }))
        .children(
            files
                .and_then(|draft| draft.notice.as_ref())
                .map(|notice| div().sovra_text(TextRole::Small, cx).child(notice.clone())),
        )
        .children(
            files
                .and_then(|draft| {
                    draft.files.iter().find_map(|file| {
                        if let AttachmentState::Failed { message, .. } = file {
                            Some(message)
                        } else {
                            None
                        }
                    })
                })
                .map(|message| {
                    div()
                        .sovra_text(TextRole::Small, cx)
                        .text_color(cx.theme().danger)
                        .child(message.clone())
                }),
        )
        .children(state.file_setup.as_ref().map(|setup| {
            let purpose = setup.purpose;
            v_flex()
                .id("attachment-model-guidance")
                .test_support()
                .w_full()
                .gap(t.space.small)
                .p(t.space.medium)
                .sovra_surface(Surface::Subtle, cx)
                .child(
                    div()
                        .sovra_text(TextRole::Body, cx)
                        .child(setup.message.clone()),
                )
                .child(
                    design::primary_button("attachment-choose-model", "Help me choose an AI", cx)
                        .on_click(cx.listener(move |shell, _, window, cx| {
                            shell.open_file_model_setup(purpose, window, cx);
                        })),
                )
        }))
        .children(crate::team_view::composer_team_note(shell, cx))
        .children(crate::voice_view::composer_status(shell, cx))
        .child(
            bar.child(design::pill_slot(render_options(shell, cx), cx))
                .children(chip_in_box.map(|chip| design::pill_chip_slot(chip, cx)))
                .child(design::pill_field(
                    v_flex()
                        .id("chat-composer-input")
                        .test_support()
                        .map(|area| {
                            crate::keyboard::around_box(
                                area,
                                &shell.composer_area,
                                shell.before_message_box.then_some("Your message"),
                                composer_input,
                            )
                        })
                        .w_full()
                        .min_w_0()
                        // The pill's own inset is the room above and below
                        // the words, so one line makes the drawing's 52.
                        .gap(t.space.hair)
                        .child(
                            Textarea::new(composer_input)
                                .on_paste({
                                    let view = cx.entity().downgrade();
                                    move |item, _, cx| {
                                        if crate::remote_control_view::is_remote_input(cx) {
                                            return true;
                                        }
                                        let mut paths = item
                                            .entries()
                                            .iter()
                                            .filter_map(|entry| match entry {
                                                ClipboardEntry::ExternalPaths(paths) => {
                                                    Some(paths.paths())
                                                }
                                                _ => None,
                                            })
                                            .flatten()
                                            .take(MAX_ATTACHMENTS + 1)
                                            .peekable();
                                        if paths.peek().is_some() {
                                            return view
                                                .update(cx, |shell, cx| {
                                                    shell.add_files(paths.cloned().collect(), cx);
                                                })
                                                .is_ok();
                                        }
                                        if item
                                            .entries()
                                            .iter()
                                            .any(|entry| matches!(entry, ClipboardEntry::String(_)))
                                        {
                                            return false;
                                        }
                                        if let Some(ClipboardEntry::Image(image)) = item
                                            .entries()
                                            .iter()
                                            .find(|entry| matches!(entry, ClipboardEntry::Image(_)))
                                        {
                                            return view
                                                .update(cx, |shell, cx| {
                                                    shell.add_pasted_image(image, cx);
                                                })
                                                .is_ok();
                                        }
                                        false
                                    }
                                })
                                .token(move |token, _, cx| {
                                    let Some((_, title, icon)) = selected_skill
                                        .as_ref()
                                        .filter(|(range, _, _)| *range == token.range())
                                    else {
                                        return div()
                                            .child(token.token().text().clone())
                                            .into_any_element();
                                    };
                                    let mut pill = crate::widgets::skill_pill::pill(
                                        "composer-skill-pill",
                                        title,
                                        *icon,
                                        cx,
                                    )
                                    .h(token.line_height())
                                    .max_w(token.available_width());
                                    if token.is_selected() {
                                        pill = pill.bg(cx.theme().selection);
                                    }
                                    pill.into_any_element()
                                })
                                .aria_label(design::chrome(cx, ChromeKey::ChatComposerA11y))
                                .appearance(false)
                                .bordered(false),
                        )
                        .children(skill_placeholder.map(|placeholder| {
                            div()
                                .id("composer-skill-placeholder")
                                .test_support()
                                .w_full()
                                .min_w_0()
                                .cursor_text()
                                .aria_label(placeholder.clone())
                                .sovra_text(TextRole::Body, cx)
                                .text_color(cx.theme().muted_foreground)
                                .text_ellipsis()
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|shell, _, window, cx| {
                                        shell.focus_message_box(window, cx);
                                    }),
                                )
                                .child(placeholder)
                        })),
                    cx,
                ))
                .child(design::pill_slot(
                    crate::voice_view::microphone(shell, cx),
                    cx,
                ))
                .children(generating.then(|| {
                    design::pill_slot(
                        design::round_icon_button("composer-stop-btn", c.send_size)
                            .icon(IconName::Square)
                            .accessibility_label(design::chrome(cx, ChromeKey::ChatStop))
                            .bg(cx.theme().danger)
                            .text_color(cx.theme().danger_foreground)
                            .on_click(cx.listener(|shell, _, window, cx| {
                                shell.stop_generating(window, cx);
                            })),
                        cx,
                    )
                }))
                .child(design::pill_slot(send, cx)),
        )
        .children(render_hint(shell, has_files, cx))
}

impl Shell {
    /// Opens the list of models over the chat.
    pub(crate) fn choose_chat_model(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.chat_model_picker = Some(ChatModelPicker::new(window, cx));
        cx.notify();
    }

    /// For a press on the box itself, or beside its words. Everything else goes through
    /// [`Self::return_to_message_box`].
    pub(crate) fn focus_message_box(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.composer_input
            .read(cx)
            .focus_handle(cx)
            .focus(window, cx);
    }

    /// Whether Enter in the message box does something now: words or files are sent,
    /// and an open help card starts what it is about.
    fn enter_acts_in_message_box(&self, cx: &App) -> bool {
        !self.draft_in_the_box(cx).trim().is_empty()
            || self.skill_menu.help.is_some()
            || self
                .state
                .file_drafts
                .get(&self.state.session_id)
                .is_some_and(|draft| !draft.files.is_empty())
    }

    /// Gives the chat the keyboard after something else had it: a pane, another page, a
    /// button beside the box. A person who pressed that with Enter may press Enter twice,
    /// and must not send a message they are still writing. So the area around the box gets
    /// it then. A box that has it already keeps it: what was typed there is answered there.
    pub(crate) fn return_to_message_box(&self, window: &mut Window, cx: &mut Context<Self>) {
        let there = self
            .composer_input
            .read(cx)
            .focus_handle(cx)
            .is_focused(window);
        if !there && self.keyboard.by_key() && self.enter_acts_in_message_box(cx) {
            self.composer_area.focus(window, cx);
        } else {
            self.focus_message_box(window, cx);
        }
    }

    /// Enter in the message box, also while a menu stands over it. One press does one
    /// thing: when it put words into the box, holding it a little long does not send them.
    pub(crate) fn enter_in_message_box(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.keyboard.enter_is_held() {
            return;
        }
        let before = self.composer_input.read(cx).value();
        self.submit_composer(window, cx);
        let now = self.composer_input.read(cx).value();
        if now != before && !now.is_empty() {
            self.keyboard.enter_put_words();
        }
    }
}

/// The most lines the message box grows to before its text scrolls.
pub(crate) const MOST_LINES: usize = 6;
/// The same in a short window under the group this chat uses, which is always seen: a
/// taller message would push **Send** out of view there. The words of the pill stand
/// at 15 on a taller line than before, so two of them take the room three did.
const LINES_UNDER_A_GROUP: usize = 2;

impl Shell {
    /// Gives the message box the lines there is room for, when that changed.
    pub(crate) fn fit_message_box(&mut self, cx: &mut Context<Self>) {
        let lines = if self.short_window && !self.state.chat_groups.mine().is_empty() {
            LINES_UNDER_A_GROUP
        } else {
            MOST_LINES
        };
        if self.box_lines != lines {
            self.box_lines = lines;
            self.composer_input
                .update(cx, |input, cx| input.set_auto_grow(1, lines, cx));
        }
    }
}

/// The line over the message box: the AI that answers, and the group this chat uses.
/// A computer in no group has the AI alone there.
fn choices(
    model: Option<AnyElement>,
    group: Option<AnyElement>,
    short: bool,
    cx: &Context<Shell>,
) -> Option<AnyElement> {
    let t = design::tokens(cx);
    let Some(group) = group else {
        return model.map(|model| h_flex().w_full().min_w_0().child(model).into_any_element());
    };
    Some(
        h_flex()
            .id("composer-choices")
            .test_support()
            .w_full()
            .min_w_0()
            .items_center()
            .gap(t.space.compact)
            // One line in a short window: both names give way there.
            .when(!short, gpui_kit::Styled::flex_wrap)
            .children(model.map(|model| h_flex().min_w_0().child(model)))
            .child(h_flex().min_w_0().child(group))
            .into_any_element(),
    )
}

/// The chip that says who answers: the model in an ordinary chat, "To" and the
/// helper or the team in their chat. A press opens the list of models either way.
fn chat_model_controls(shell: &Shell, cx: &mut Context<Shell>) -> impl IntoElement + use<> {
    let models = shell.models();
    let models = models.read(cx);
    let listed = models.switchable_chat_models();
    let current = listed
        .iter()
        .find(|m| Some(&m.key) == models.state.preferences.active.as_ref());
    let name = current.map_or(readout::NO_CHAT_MODEL, |m| m.choice_label.as_str());
    let t = design::tokens(cx);
    let to = crate::chat_view::recipient(&shell.state);
    let (lead, shown) = match &to {
        Some(who) => (Some("To"), who.clone()),
        None => (None, name.to_owned()),
    };
    design::message_chip_button(
        "chat-model-chip",
        design::ChipKind::To,
        lead,
        shown,
        shell.chat_model_picker.is_some(),
        cx,
    )
    // The phones find the button by its spoken label. A person only needs the name.
    .accessibility_label(readout::chat_model_chip_label(name))
    .tooltip(if to.is_some() {
        format!("Answers with {name}. Press to choose another AI")
    } else {
        "Choose the AI that answers".to_owned()
    })
    .disabled(models.pending_activation.is_some())
    .when(shell.short_window, |chip| {
        chip.h(t.layout.compact_control_height)
            .min_h(t.layout.compact_control_height)
    })
    .on_click(cx.listener(|shell, _, window, cx| shell.choose_chat_model(window, cx)))
}

/// Own the search only while choosing. The draft and the transcript stay in
/// their original entities, even when the picker fills a very short chat pane.
pub(crate) struct ChatModelPicker {
    search: Entity<InputState>,
    _events: Subscription,
    scroll: ScrollHandle,
    shown: usize,
}

impl ChatModelPicker {
    fn new(window: &mut Window, cx: &mut Context<Shell>) -> Self {
        let search =
            cx.new(|cx| InputState::new(window, cx).placeholder("Search by model or provider"));
        let events = cx.subscribe_in(&search, window, |shell, _, event, _, cx| {
            if matches!(event, InputEvent::Change)
                && let Some(picker) = &mut shell.chat_model_picker
            {
                picker.shown = readout::MODEL_PAGE;
                picker.scroll.set_offset(gpui_kit::Point::default());
                cx.notify();
            }
        });
        search.read(cx).focus_handle(cx).focus(window, cx);
        Self {
            search,
            _events: events,
            scroll: ScrollHandle::new(),
            shown: readout::MODEL_PAGE,
        }
    }

    fn close(shell: &mut Shell, window: &mut Window, cx: &mut Context<Shell>) {
        shell.chat_model_picker = None;
        shell.return_to_message_box(window, cx);
        cx.notify();
    }

    pub(crate) fn render(
        &self,
        shell: &Shell,
        cx: &mut Context<Shell>,
    ) -> impl IntoElement + use<> {
        let t = design::tokens(cx);
        let models = shell.models();
        let models = models.read(cx);
        let listed = models.switchable_chat_models();
        let pending = models.pending_activation.is_some();
        let active = models.state.preferences.active.clone();
        let current_name = listed
            .iter()
            .find(|model| Some(&model.key) == active.as_ref())
            .map_or(readout::NO_CHAT_MODEL, |model| model.choice_label.as_str());
        let status = format!("Current model: {current_name}");
        let query = self.search.read(cx).value().to_lowercase();
        let matches: Vec<_> = listed
            .iter()
            .enumerate()
            .filter(|(_, model)| {
                query
                    .split_whitespace()
                    .all(|word| model.search_text.contains(word))
            })
            .collect();
        let current = matches
            .iter()
            .position(|(_, model)| Some(&model.key) == active.as_ref());
        let page = readout::model_page(matches.len(), self.shown, current);
        let mut menu = v_flex()
            .id("chat-models")
            .test_support()
            .role(Role::RadioGroup)
            .aria_label(readout::CHAT_MODELS)
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .gap(t.space.hair);
        let note = if !listed
            .iter()
            .any(|model| Some(&model.key) != active.as_ref())
        {
            Some(readout::NO_OTHER_MODELS)
        } else if matches.is_empty() {
            Some("No matching models. Try another name.")
        } else {
            None
        };
        if let Some(note) = note {
            menu = menu.child(
                div()
                    .id("chat-models-empty")
                    .test_support()
                    .role(Role::Note)
                    .aria_label(note)
                    .whitespace_normal()
                    .sovra_text(TextRole::Caption, cx)
                    .text_color(t.text_secondary)
                    .child(note),
            );
        }
        for &index in &page {
            let (id, model) = matches[index];
            let key = model.key.clone();
            let current = Some(index) == current;
            menu = menu.child(
                design::button(format!("chat-model-{id}"), "", cx)
                    .ghost()
                    .w_full()
                    .h_auto()
                    .flex_shrink_0()
                    .py(t.space.small)
                    .selected(current)
                    .toggled(current)
                    .accessibility_label(model.choice_label.clone())
                    .child(
                        design::row_line(cx)
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .whitespace_normal()
                                    .child(model.choice_label.clone()),
                            )
                            .children(current.then(|| Icon::new(IconName::Check).small())),
                    )
                    .disabled(pending)
                    .on_click(cx.listener(move |shell, _, window, cx| {
                        if !current {
                            shell.models().update(cx, |models, cx| {
                                // A file-model assignment left open on Models must not
                                // redirect a choice made from the chat composer.
                                models.choosing_purpose = None;
                                models.choose_model(&key, cx);
                            });
                        }
                        Self::close(shell, window, cx);
                    })),
            );
        }
        if readout::model_page_has_more(matches.len(), &page) {
            menu = menu.child(
                design::button("chat-models-more", readout::SHOW_MORE_MODELS, cx)
                    .w_full()
                    .flex_shrink_0()
                    .accessibility_label(readout::SHOW_MORE_MODELS)
                    .on_click(cx.listener(|shell, _, _, cx| {
                        if let Some(picker) = &mut shell.chat_model_picker {
                            picker.shown += readout::MODEL_PAGE;
                            cx.notify();
                        }
                    })),
            );
        }
        v_flex()
            .id("chat-model-picker")
            .test_support()
            .size_full()
            .min_w_0()
            .min_h_0()
            .max_w(t.chat.column_width)
            .mx_auto()
            .p(t.space.small)
            .gap(t.space.small)
            .capture_key_down(cx.listener(|shell, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" {
                    cx.stop_propagation();
                    Self::close(shell, window, cx);
                }
            }))
            .child(
                h_flex()
                    .w_full()
                    .flex_shrink_0()
                    .gap(t.space.small)
                    .child(
                        div()
                            .id("chat-model-current")
                            .test_support()
                            .role(Role::Status)
                            .aria_label(status.clone())
                            .flex_1()
                            .min_w_0()
                            .text_ellipsis()
                            .sovra_text(TextRole::Body, cx)
                            .child(status),
                    )
                    .child(
                        design::button("chat-model-cancel", readout::CANCEL_MODEL_CHANGE, cx)
                            .ghost()
                            .flex_shrink_0()
                            .accessibility_label(readout::CANCEL_MODEL_CHANGE)
                            .on_click(
                                cx.listener(|shell, _, window, cx| Self::close(shell, window, cx)),
                            ),
                    ),
            )
            .child(
                Input::new(&self.search)
                    .id("chat-model-search")
                    .aria_label("Search chat models")
                    .cleanable(true)
                    .w_full()
                    .flex_shrink_0(),
            )
            .child(
                div()
                    .id("chat-model-scroll")
                    .test_support()
                    .role(Role::ScrollView)
                    .aria_label("Chat model choices")
                    .w_full()
                    .min_h_0()
                    .flex_1()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .child(menu),
            )
    }
}

/// The line under the message box. An empty chat always shows how to get help.
/// Once the conversation shows anything, tips are secondary: a window short for its
/// text size leaves them out so the conversation keeps room to read. Notes about
/// attached files always stay.
fn render_hint(shell: &Shell, has_files: bool, cx: &Context<Shell>) -> Option<AnyElement> {
    let state = &shell.state;
    let generating = state.is_generating;
    let row = h_flex().w_full().justify_center();
    let conversation = !state.messages.is_empty()
        || state
            .connections
            .outbound_messages
            .iter()
            .any(|message| message.session_id == state.session_id)
        || state.terminal.calls_for(&state.session_id).next().is_some()
        // What a workflow asks is a line of the conversation, also of an empty one.
        || shell.asks_in_chat(cx).is_some();
    if (shell.short_window && conversation || state.chat_project().is_some()) && !has_files {
        return None;
    }
    if state.messages.is_empty()
        && !generating
        && !has_files
        && shell.composer_input.read(cx).value().is_empty()
        && !shell.started_chat_drafts.contains(&state.session_id)
    {
        return Some(
            row.child(render_help_hint(&state.session_id, cx))
                .into_any_element(),
        );
    }
    let hint = if has_files && generating {
        design::chrome(cx, ChromeKey::ChatHintFilesGenerating)
    } else if has_files {
        design::chrome(cx, ChromeKey::ChatHintFiles)
    } else if generating {
        design::chrome(cx, ChromeKey::ChatHintGenerating)
    } else {
        design::chrome(cx, ChromeKey::ChatHintIdle)
    };
    Some(
        row.child(
            div()
                .id("composer-hint")
                .test_support()
                // Wrap inside the column; without a width limit the hint keeps its
                // one-line width and spills past both edges at large text sizes.
                .min_w_0()
                .max_w_full()
                .aria_label(hint)
                .sovra_text(TextRole::Fine, cx)
                .text_color(cx.theme().muted_foreground)
                .child(design::text_with_slash_pills("composer", hint, cx)),
        )
        .into_any_element(),
    )
}

fn render_help_hint(session_id: &str, cx: &Context<Shell>) -> impl IntoElement + use<> {
    let hint = design::chrome(cx, ChromeKey::ChatWelcomeHelpHint);
    let motion = design::tokens(cx).motion;
    let label = div()
        .id("chat-welcome-help-hint")
        .test_support()
        // Keep the complete instruction available to screen readers while it is typed.
        .aria_label(hint)
        .relative()
        .w_full()
        .min_w_0()
        .text_center()
        .sovra_text(TextRole::Caption, cx)
        .text_color(cx.theme().muted_foreground);
    let Some((before, after)) = hint.split_once("/help") else {
        return label
            .child(design::text_with_slash_pills("welcome", hint, cx))
            .into_any_element();
    };
    // The pill stays put. Only the letters after it are typed, and the hidden
    // "help" reserves the width so the message box does not jump.
    let typed = h_flex()
        .items_center()
        .child(design::slash_pill(
            gpui_kit::SharedString::from("welcome-slash-pill-1"),
            cx,
        ))
        .child(
            div()
                .relative()
                .child(div().opacity(0.).child("help▏"))
                .child(
                    // The composer is drawn inside `Shell::render`, so whatever moves here
                    // redraws the whole window each time it changes: `TypedHelp` asks for
                    // that only when its next letter is due, and it ends.
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .child(design::TypedHelp::new(format!("help-hint-{session_id}"))),
                ),
        );
    label
        .child(
            h_flex()
                .w_full()
                .flex_wrap()
                .items_center()
                .justify_center()
                .gap(design::tokens(cx).space.hair)
                .child(before.to_string())
                .child(if motion.help_hint.is_zero() {
                    h_flex()
                        .items_center()
                        .child(design::slash_pill(
                            gpui_kit::SharedString::from("welcome-slash-pill-1"),
                            cx,
                        ))
                        .child("help")
                        .into_any_element()
                } else {
                    typed.into_any_element()
                })
                .child(after.to_string()),
        )
        .into_any_element()
}

/// Native popovers keep secondary controls reachable without a permanent toolbar.
fn render_options(shell: &Shell, cx: &Context<Shell>) -> impl IntoElement + use<> {
    let view = cx.entity().downgrade();
    let t = design::tokens(cx);
    Popover::new("composer-options-popover")
        .anchor(gpui_kit::Anchor::BottomLeft)
        .open(shell.chat.composer_options_open)
        .on_open_change(cx.listener(|shell, open, _, cx| {
            shell.chat.composer_options_open = *open;
            if *open {
                shell.skill_menu.dismissed = true;
                shell.voice.open = false;
            }
            shell.refresh(cx);
        }))
        .trigger(
            design::round_icon_button("composer-options", t.chat.send_size)
                .ghost()
                .icon(IconName::Plus)
                .tooltip("Attachments, helpers and thinking")
                .accessibility_label("Chat options"),
        )
        .content(move |_, _, cx| {
            view.update(cx, |shell, cx| {
                render_options_content(shell, cx).into_any_element()
            })
            .unwrap_or_else(|_| div().into_any_element())
        })
}

fn render_options_content(shell: &Shell, cx: &mut Context<Shell>) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let current = shell.ai_tiers().read(cx).shown_chat_thinking(cx);
    let sorting_on = shell
        .models()
        .read(cx)
        .state()
        .preferences
        .tier_routing
        .enabled;
    v_flex()
        .id("composer-options-content")
        .test_support()
        .w(t.layout.composer_menu_width)
        .max_h(if shell.short_window {
            t.layout.composer_menu_compact_max_height
        } else {
            t.layout.composer_menu_max_height
        })
        .min_h_0()
        .overflow_y_scroll()
        .gap(t.space.compact)
        .child(
            design::menu_row(
                "composer-add-files",
                Some(gpui_kit::assets::IconName::Paperclip),
                "Attach files",
                cx,
            )
            .accessibility_label(design::chrome(cx, ChromeKey::ChatAddFiles))
            .on_click(cx.listener(|shell, _, window, cx| {
                shell.chat.composer_options_open = false;
                shell.choose_files(window, cx);
            })),
        )
        .when(
            shell.composer_input.read(cx).value().is_empty()
                && shell
                    .state
                    .projects
                    .book
                    .all()
                    .iter()
                    .any(sovra_core::projects::Project::is_active)
                && shell
                    .state
                    .file_drafts
                    .get(&shell.state.session_id)
                    .is_none_or(|draft| draft.files.is_empty()),
            |menu| {
                menu.child(
                    design::menu_row(
                        "composer-mention-project",
                        Some(gpui_kit::assets::IconName::Folder),
                        "Mention a project",
                        cx,
                    )
                    .tooltip("Type @ to choose a project")
                    .on_click(cx.listener(|shell, _, window, cx| {
                        shell.chat.composer_options_open = false;
                        if shell.composer_input.read(cx).value().is_empty() {
                            shell.offer_words("@", window, cx);
                        }
                        shell.return_to_message_box(window, cx);
                    })),
                )
            },
        )
        .child(crate::team_view::composer_team_button(shell, cx))
        .child(
            div()
                .mt(t.space.small)
                .sovra_text(TextRole::Caption, cx)
                .child("Thinking"),
        )
        .child(
            v_flex()
                .id("composer-thinking")
                .test_support()
                .w_full()
                .min_w_0()
                .aria_label(current.label())
                .children(
                    ThinkingLevel::ALL
                        .iter()
                        .copied()
                        .enumerate()
                        .map(|(index, level)| {
                            design::menu_row(
                                ("composer-thinking-option", index),
                                None,
                                level.label(),
                                cx,
                            )
                            .selected(level == current)
                            .toggled(level == current)
                            .on_click(cx.listener(
                                move |shell, _, window, cx| {
                                    shell.chat.composer_options_open = false;
                                    shell.choose_chat_thinking(level, window, cx);
                                },
                            ))
                        }),
                ),
        )
        .when(sorting_on, |menu| {
            menu.child(
                div()
                    .id("composer-thinking-note")
                    .test_support()
                    .w_full()
                    .min_w_0()
                    .whitespace_normal()
                    .aria_label("Each difficulty keeps its own thinking level.")
                    .sovra_text(TextRole::Caption, cx)
                    .text_color(cx.theme().muted_foreground)
                    .child("Each difficulty keeps its own thinking level."),
            )
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::component::Root;
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{TestAppContext, px, size};
    use sovra_core::{Command, NavTab};
    use sovra_runtime::Client;

    #[gpui_kit::test]
    fn help_hint_is_available_without_an_ai_and_returns_for_each_new_chat(cx: &mut TestAppContext) {
        let (client, commands, _events) = Client::loopback();
        cx.update(|cx| crate::init(client, cx));
        let mut shell = None;
        let window = cx.open_window(size(px(1100.), px(720.)), |window, cx| {
            let view = cx.new(|cx| Shell::new(0, window, cx));
            shell = Some(view.clone());
            Root::new(view, window, cx)
        });
        let shell = shell.unwrap();
        cx.update_window(window.into(), |_, window, cx| {
            shell.update(cx, |shell, cx| {
                shell.state.models_loaded = true;
                shell.state.has_active_llm = false;
                shell.refresh(cx);
            });
            window.render_frame(cx);
            assert!(window.find("chat-welcome-help-hint").visible());
            assert!(window.find("welcome-slash-pill-1").visible());
            assert!(shell.read(cx).composer_input.read(cx).value().is_empty());
            assert_eq!(window.find("composer-send-btn").disabled(), Some(true));

            shell.update(cx, |shell, cx| {
                shell.fill_composer_draft("hello", window, cx);
            });
            window.render_frame(cx);
            assert!(window.try_find("chat-welcome-help-hint").is_none());
            assert!(window.find("composer-slash-pill-1").visible());
            assert!(window.find("composer-hint").label().unwrap().contains('/'));
        })
        .unwrap();
        // Input change subscriptions run after the update, just as between real keystrokes.
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| {
            shell.update(cx, |shell, cx| shell.fill_composer_draft("", window, cx));
            window.render_frame(cx);
            assert!(window.try_find("chat-welcome-help-hint").is_none());
        })
        .unwrap();
        cx.run_until_parked();

        for _ in 0..2 {
            cx.update_window(window.into(), |_, window, cx| {
                shell.update(cx, |shell, cx| shell.start_new_chat(window, cx));
                window.render_frame(cx);
                assert!(window.find("chat-welcome-help-hint").visible());
                shell.update(cx, |shell, cx| {
                    shell.fill_composer_draft("/help ", window, cx);
                });
                window.render_frame(cx);
            })
            .unwrap();
            cx.run_until_parked();
            cx.update_window(window.into(), |_, window, cx| {
                shell.update(cx, |shell, cx| shell.submit_composer(window, cx));
                window.render_frame(cx);
                assert!(window.find("chat-skill-help").visible());
                window.click("help-open-action", cx);
                window.render_frame(cx);
                assert_eq!(shell.read(cx).state.active_tab, NavTab::Skills);
                shell.update(cx, |shell, cx| shell.select_tab(NavTab::Chat, cx));
                window.render_frame(cx);
                assert!(window.try_find("chat-welcome-help-hint").is_none());
            })
            .unwrap();
            cx.run_until_parked();
        }
        assert!(
            !std::iter::from_fn(|| commands.try_recv().ok())
                .any(|command| matches!(command, Command::RunPrompt { .. }))
        );
    }
}

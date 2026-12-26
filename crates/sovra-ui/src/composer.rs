//! Multiline native chat input: a quiet surface with violet focus treatment,
//! a round send button and a distinct stop button.
//! Enter sends, Shift+Enter adds a line, Stop cancels.

use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, IconName, Selectable as _,
    button::ButtonVariants as _,
    h_flex,
    input::{Input, InputEvent, InputState, Textarea},
    popover::Popover,
    v_flex,
};
use gpui_kit::{
    AnimationExt as _, AnyElement, App, AppContext as _, ClipboardEntry, Context, Entity,
    ExternalPaths, Focusable as _, InteractiveElement as _, IntoElement, KeyDownEvent, MouseButton,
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
            "Add todo to " => {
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
    let selected_skill = leading.map(|(skill, range)| {
        (
            range,
            skill.title.clone(),
            crate::skill_library::skill_icon(skill),
        )
    });
    // A short window gives this padding to the conversation. The review
    // actions have to fit in that pane, and the message box was taking it.
    let short = shell.short_window;
    let asking = shell.unsent_question(cx);
    let mut bar = h_flex()
        .id("sovra-composer-bar")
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
        .w_full()
        .items_end()
        .gap(t.space.hair)
        .pl(t.space.medium)
        .pr(t.space.small)
        .py(if short { t.space.hair } else { t.space.small })
        .bg(c.composer_background)
        .rounded(c.composer_radius)
        .border_1()
        .border_color(if chat.composer_focused {
            c.composer_focus_border
        } else {
            c.composer_border
        });
    if chat.composer_focused {
        bar = bar.shadow(vec![c.composer_focus_glow.clone()]);
    }
    if design::is_rtl(cx) {
        bar = bar.flex_row_reverse();
    }
    let send = design::round_icon_button("composer-send-btn", c.send_size)
        .icon(IconName::ArrowUp)
        .accessibility_label(if generating {
            design::chrome(cx, ChromeKey::ChatQueue)
        } else {
            design::chrome(cx, ChromeKey::ChatSend)
        })
        .disabled(!can_send)
        .on_click(cx.listener(|shell, _, window, cx| shell.submit_composer(window, cx)));
    let send = if can_send {
        send.bg(c.send_ready_background)
            .text_color(c.send_ready_foreground)
    } else {
        send.ghost().text_color(c.send_idle_foreground)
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
            t.space.medium
        })
        .gap(if short { t.space.hair } else { t.space.compact })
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
        // A short window has room for the question or for these, and the question waits.
        .children((!short || asking.is_none()).then_some(model_controls))
        .children(shell.skill_menu.notice.as_deref().or(hint).map(|notice| {
            div()
                .id("skill-command-notice")
                .test_support()
                // Announced, and readable over remote control ("Usage: /table …").
                .role(Role::Alert)
                .aria_label(notice.to_owned())
                .sovra_text(TextRole::Caption, cx)
                .child(design::text_with_slash_pills("skill-notice", notice, cx))
        }))
        .children(asking)
        .children(crate::projects_view::composer_strip(shell, cx))
        .children((!state.queued_prompts.is_empty()).then(|| {
            div()
                .id("composer-queue-strip")
                .sovra_text(TextRole::Caption, cx)
                .text_color(t.text_secondary)
                .child(match state.queued_prompts.len() {
                    1 => "1 message waiting to send. Stop puts it back in the box.".to_owned(),
                    count => {
                        format!("{count} messages waiting to send. Stop puts them back in the box.")
                    }
                })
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
        .children(files.and_then(|draft| draft.notice.as_ref()).map(|notice| {
            div()
                .sovra_text(TextRole::Caption, cx)
                .child(notice.clone())
        }))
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
                        .sovra_text(TextRole::Caption, cx)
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
            bar.child(render_options(shell, cx))
                .child(
                    v_flex()
                        .id("chat-composer-input")
                        .test_support()
                        .track_focus(&shell.composer_area)
                        // Only then does it need a name. A phone reads every name on the
                        // page, and the box has one already.
                        .when(shell.before_message_box, |area| {
                            area.role(Role::Group).aria_label("Your message")
                        })
                        // A press beside the words is a press on the box.
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|shell, _, window, cx| {
                                shell.focus_message_box(window, cx);
                                window.prevent_default();
                            }),
                        )
                        // So is typing on around it.
                        .on_key_down(cx.listener(|shell, key: &KeyDownEvent, window, cx| {
                            if shell.composer_area.is_focused(window)
                                && let Some(letter) = crate::keyboard::letter(key)
                            {
                                shell.focus_message_box(window, cx);
                                shell.composer_input.update(cx, |input, cx| {
                                    input.insert(letter.to_owned(), window, cx);
                                });
                                cx.stop_propagation();
                            }
                        }))
                        .flex_1()
                        .min_w_0()
                        .py(t.space.compact)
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
                )
                .child(crate::voice_view::microphone(shell, cx))
                .children(generating.then(|| {
                    design::round_icon_button("composer-stop-btn", c.send_size)
                        .icon(IconName::Square)
                        .accessibility_label(design::chrome(cx, ChromeKey::ChatStop))
                        .bg(cx.theme().danger)
                        .text_color(cx.theme().danger_foreground)
                        .on_click(
                            cx.listener(|shell, _, window, cx| shell.stop_generating(window, cx)),
                        )
                }))
                .child(send),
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

fn chat_model_controls(shell: &Shell, cx: &mut Context<Shell>) -> impl IntoElement + use<> {
    let models = shell.models();
    let models = models.read(cx);
    let listed = models.switchable_chat_models();
    let current = listed
        .iter()
        .find(|m| Some(&m.key) == models.state.preferences.active.as_ref());
    let label =
        readout::chat_model_chip_label(current.map_or(readout::NO_CHAT_MODEL, |m| &m.choice_label));
    let t = design::tokens(cx);
    design::button("chat-model-chip", label.clone(), cx)
        .ghost()
        .flex_shrink_0()
        .accessibility_label(label)
        .disabled(models.pending_activation.is_some())
        .when(shell.short_window, |chip| {
            chip.h(t.layout.compact_control_height)
                .min_h(t.layout.compact_control_height)
                .px(t.space.small)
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
                    .justify_start()
                    .py(t.space.small)
                    .when(current, |button| button.icon(IconName::Check))
                    .selected(current)
                    .toggled(current)
                    .accessibility_label(model.choice_label.clone())
                    .child(
                        div()
                            .min_w_0()
                            .whitespace_normal()
                            .child(model.choice_label.clone()),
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
        || state.terminal.calls_for(&state.session_id).next().is_some();
    if shell.short_window && conversation && !has_files {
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
                .sovra_text(TextRole::Caption, cx)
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
                .child(div().absolute().top_0().left_0().with_animation(
                    gpui_kit::SharedString::from(format!("help-hint-{session_id}")),
                    design::help_hint_typing(motion.help_hint),
                    move |text, progress| text.child(design::help_hint_command(progress)),
                )),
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
            design::button("composer-add-files", "Attach files", cx)
                .ghost()
                .w_full()
                .justify_start()
                .icon(gpui_kit::assets::IconName::Paperclip)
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
                    design::button("composer-mention-project", "Mention a project", cx)
                        .ghost()
                        .w_full()
                        .justify_start()
                        .icon(gpui_kit::assets::IconName::Folder)
                        .accessibility_label("Mention a project")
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
                            design::button(("composer-thinking-option", index), level.label(), cx)
                                .ghost()
                                .w_full()
                                .justify_start()
                                .selected(level == current)
                                .toggled(level == current)
                                .accessibility_label(level.label())
                                .on_click(cx.listener(move |shell, _, window, cx| {
                                    shell.chat.composer_options_open = false;
                                    shell.choose_chat_thinking(level, window, cx);
                                }))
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
    use std::time::Duration;

    #[test]
    fn the_help_hint_is_typed_three_times_and_stays_whole() {
        let typing = design::help_hint_typing(Duration::from_secs(4));
        assert!(typing.oneshot, "it ends");
        assert_eq!(typing.duration, Duration::from_secs(12));
        // Ten pictures a second for twelve seconds, and the last one for good.
        let pictures: Vec<_> = (0..=120_u8)
            .map(|picture| design::help_hint_command(f32::from(picture) / 120.))
            .collect();
        let begun = pictures
            .windows(2)
            .filter(|two| two[0] == "help" && two[1] == "▏")
            .count();
        assert_eq!((pictures[0], begun), ("▏", 2), "{pictures:?}");
        assert_eq!(pictures[120], "help");
        // GPUI's own arithmetic may come out a little past the end.
        assert_eq!(design::help_hint_command(1.01), "help");
    }

    /// Counts how often the hint's typing has it drawn.
    struct Typing(std::rc::Rc<std::cell::Cell<usize>>);

    impl gpui_kit::Render for Typing {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            self.0.set(self.0.get() + 1);
            div().with_animation(
                "typing",
                design::help_hint_typing(Duration::from_millis(20)),
                |text, progress| text.child(design::help_hint_command(progress)),
            )
        }
    }

    #[gpui_kit::test]
    fn the_help_hint_asks_for_no_picture_once_it_is_typed(cx: &mut TestAppContext) {
        let drawn = std::rc::Rc::new(std::cell::Cell::new(0));
        let count = drawn.clone();
        let _window = cx.open_window(size(px(200.), px(100.)), |_, _| Typing(count));
        let next = |cx: &mut TestAppContext| {
            // A little more than the tenth of a second between two pictures.
            cx.executor().advance_clock(Duration::from_millis(105));
            cx.run_until_parked();
            drawn.get()
        };
        cx.run_until_parked();
        let first = drawn.get();
        assert!(next(cx) > first, "it is typed while its time runs");
        // An animation's time is the real one, whatever the test's clock says.
        let begun = std::time::Instant::now();
        while begun.elapsed() < Duration::from_millis(80) {
            next(cx);
        }
        let whole = next(cx);
        for _ in 0..50 {
            assert_eq!(next(cx), whole, "it stands still");
        }
    }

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

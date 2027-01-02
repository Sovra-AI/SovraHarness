//! Shared in-chat setup and official-plugin controls for local voice.
use crate::{
    RuntimeClient,
    design::{self, SovraStyled as _, TextRole},
    shell::Shell,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Selectable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    popover::Popover,
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Anchor, AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, Role,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window,
};
use sovra_core::{
    Command,
    voice::{
        MicrophoneIssue, ReadingVoice, VoiceActivity, VoiceCommand, VoiceSetupStage, VoiceState,
    },
};

pub(crate) const SAY_PLAYBACK_ID: &str = "say-playback";

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum SayPanel {
    #[default]
    Inactive,
    Controls,
    PlayAfterSetup,
}

#[derive(Default)]
pub(crate) struct VoiceUi {
    pub(crate) state: VoiceState,
    pub(crate) levels: [u8; 9],
    pub(crate) open: bool,
    pub(crate) remove_confirm: bool,
    pub(crate) request: u64,
    pub(crate) pending: Option<(u64, String)>,
    pub(crate) awaiting_playback: bool,
    pub(crate) selected_message: Option<(String, String)>,
    pub(crate) say_panel: SayPanel,
}

impl Shell {
    pub(crate) fn voice_command(&mut self, command: VoiceCommand, cx: &mut Context<Self>) {
        if crate::remote_control_view::is_remote_input(cx) {
            self.voice.state.notice = Some("Use Voice directly on your computer.".into());
            self.refresh(cx);
            return;
        }
        if matches!(
            command,
            VoiceCommand::Cancel
                | VoiceCommand::Stop
                | VoiceCommand::SetEnabled(false)
                | VoiceCommand::Remove
        ) {
            self.voice.pending = None;
            if self.voice.say_panel == SayPanel::PlayAfterSetup {
                self.voice.say_panel = SayPanel::Controls;
            }
        }
        if cx
            .global::<RuntimeClient>()
            .0
            .send(Command::Voice(command))
            .is_err()
        {
            self.voice.pending = None;
            self.voice.awaiting_playback = false;
            self.voice.open = true;
            self.voice.state.notice =
                Some("Voice is unavailable while Sovra reconnects. Please try again.".into());
        }
        self.refresh(cx);
    }

    pub(crate) fn start_dictation(&mut self, cx: &mut Context<Self>) {
        if crate::remote_control_view::is_remote_input(cx) {
            self.voice.state.notice = Some("Use Voice directly on your computer.".into());
            self.refresh(cx);
            return;
        }
        self.voice.say_panel = SayPanel::Inactive;
        self.voice.open = true;
        self.chat.composer_options_open = false;
        self.skill_menu.dismissed = true;
        if self.voice.pending.is_none()
            && self.voice.state.ready()
            && !self.voice.state.can_retry
            && self.voice.state.activity == VoiceActivity::Idle
        {
            self.voice.request += 1;
            let request_id = self.voice.request;
            let session_id = self.state.session_id.clone();
            self.voice.pending = Some((request_id, session_id.clone()));
            self.voice_command(
                VoiceCommand::Record {
                    session_id,
                    request_id,
                },
                cx,
            );
            return;
        }
        self.refresh(cx);
    }

    pub(crate) fn read_aloud(
        &mut self,
        id: String,
        text: String,
        controls_in_panel: bool,
        cx: &mut Context<Self>,
    ) {
        if crate::remote_control_view::is_remote_input(cx) {
            self.voice.state.notice = Some("Use Voice directly on your computer.".into());
            self.refresh(cx);
            return;
        }
        self.chat.composer_options_open = false;
        self.skill_menu.dismissed = true;
        self.voice.say_panel = if id == SAY_PLAYBACK_ID {
            SayPanel::Controls
        } else {
            SayPanel::Inactive
        };
        if self.voice.state.ready() {
            self.voice.selected_message = None;
            self.voice.awaiting_playback = true;
            self.voice.open = self.voice.state.can_retry
                || is_dictating(&self.voice.state.activity)
                || controls_in_panel;
            self.voice_command(
                VoiceCommand::Speak {
                    message_id: id,
                    text,
                },
                cx,
            );
        } else {
            if !self.state.showing_chat() {
                self.select_tab(sovra_core::NavTab::Chat, cx);
            }
            self.voice.open = true;
            self.voice.selected_message = Some((id, text));
            self.refresh(cx);
        }
    }

    pub(crate) fn say_skill(
        &mut self,
        text: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if crate::remote_control_view::is_remote_input(cx) {
            self.voice.state.notice = Some("Use Voice directly on your computer.".into());
            self.skill_menu.notice = Some("Use Voice directly on your computer.".into());
            self.refresh(cx);
            return;
        }
        self.select_tab(sovra_core::NavTab::Chat, cx);
        self.skill_menu.notice = None;
        if text.is_some_and(str::is_empty) {
            self.skill_menu.notice = Some("Paste the words to read after /say.".into());
            self.refresh(cx);
            return;
        }
        if let Some(text) = text {
            if text.len() > 100_000 {
                self.skill_menu.notice = Some(
                    "This is too long to read at once. Paste a shorter passage after /say.".into(),
                );
                self.refresh(cx);
                return;
            }
            self.read_aloud(SAY_PLAYBACK_ID.into(), text.to_owned(), true, cx);
            let voice = &self.voice.state;
            if voice.supported && voice.enabled && !voice.installed {
                self.voice.say_panel = SayPanel::PlayAfterSetup;
                if voice.download.is_none() {
                    self.voice_command(VoiceCommand::Install, cx);
                }
            }
        } else if self.composer_input.read(cx).value().trim() == "/say-settings" {
            self.clear_composer(window, cx);
        }
        if self.voice.say_panel == SayPanel::Inactive {
            self.voice.say_panel = SayPanel::Controls;
        }
        self.voice.open = true;
        self.chat.composer_options_open = false;
        self.skill_menu.dismissed = true;
        self.refresh(cx);
    }

    pub(crate) fn voice_skill(
        &mut self,
        read: bool,
        arguments: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.select_tab(sovra_core::NavTab::Chat, cx);
        if read {
            let text = if arguments.trim().is_empty() {
                self.state
                    .messages
                    .iter()
                    .rev()
                    .find(|message| !message.text.trim().is_empty())
                    .map(|m| (m.id.clone(), m.text.clone()))
            } else {
                Some(("voice-skill".into(), arguments.to_owned()))
            };
            if let Some((id, text)) = text {
                self.read_aloud(id.clone(), text, id == "voice-skill", cx);
            } else {
                self.voice.state.notice = Some(
                    "Add words after /read-aloud, or choose Read aloud beside a message.".into(),
                );
                self.refresh(cx);
            }
        } else {
            // A submitted slash command is removed, while its meaningful words
            // stay as the draft that dictation will extend.
            let value = self.composer_input.read(cx).value();
            if value.trim_start().starts_with('/') {
                self.rewrite_words(arguments, window, cx);
            }
            self.start_dictation(cx);
        }
        // Voice stays on the computer. Somebody who sent this from a phone hears why
        // nothing was started.
        if crate::remote_control_view::is_remote_input(cx) {
            self.skill_menu.notice.clone_from(&self.voice.state.notice);
        }
        self.refresh(cx);
    }
}

pub(crate) fn microphone(shell: &Shell, cx: &Context<Shell>) -> AnyElement {
    let recording = shell.voice.state.activity == VoiceActivity::Recording;
    let inline = is_dictating(&shell.voice.state.activity);
    let busy = shell.voice.state.download.is_some()
        || shell.voice.state.can_retry
        || shell.voice.pending.is_some()
        || shell.voice.state.activity != VoiceActivity::Idle;
    let label = if recording {
        "Finish recording and add words to draft"
    } else if shell.voice.state.message_id.is_some() {
        "Open reading controls"
    } else if inline {
        "Voice is working; cancel beside the message box"
    } else if busy {
        "Open Voice controls"
    } else {
        "Speak instead of typing"
    };
    let trigger = design::round_icon_button("voice-microphone", design::tokens(cx).chat.send_size)
        .ghost()
        .icon(if recording {
            IconName::Square
        } else {
            IconName::Mic
        })
        .bg(if recording {
            cx.theme().danger
        } else {
            design::tokens(cx).subtle
        })
        .text_color(if recording {
            cx.theme().danger_foreground
        } else {
            cx.theme().foreground
        })
        .selected(busy && !recording)
        .tooltip(label)
        .accessibility_label(label)
        .disabled(crate::remote_control_view::is_remote_input(cx) || (inline && !recording))
        .on_click(cx.listener(move |shell, _, _, cx| {
            if recording {
                shell.voice_command(VoiceCommand::FinishRecording, cx);
                shell.voice.open = true;
                shell.refresh(cx);
            } else if busy {
                shell.voice.open = true;
                shell.refresh(cx);
            } else {
                shell.start_dictation(cx);
            }
        }));
    // A popover opens on mouse-down and moves focus before the button's click.
    // Direct recording controls must complete their click without opening a panel.
    if inline
        || (shell.voice.pending.is_some() && !shell.voice.state.can_retry)
        || (shell.voice.state.ready() && !busy && !shell.voice.open)
    {
        return trigger.into_any_element();
    }
    let view = cx.entity().downgrade();
    Popover::new("voice-popover")
        .anchor(Anchor::BottomRight)
        .open(
            shell.voice.open
                && !inline
                && (shell.voice.pending.is_none() || shell.voice.state.can_retry),
        )
        .on_open_change(cx.listener(|shell, open, _, cx| {
            shell.voice.open = *open;
            if *open {
                shell.skill_menu.dismissed = true;
                shell.chat.composer_options_open = false;
            }
            shell.refresh(cx);
        }))
        .trigger(trigger)
        .content(move |_, _, cx| {
            view.update(cx, |shell, cx| {
                let t = design::tokens(cx);
                gpui_kit::div()
                    .id("voice-panel-popup")
                    .test_support()
                    .aria_label("Voice controls")
                    // This surface paints outside the composer, while its inner pane scrolls.
                    .aria_expanded(true)
                    .child(
                        v_flex()
                            .id("voice-panel-scroll")
                            .test_support()
                            .w(t.layout.composer_menu_width)
                            .max_h(if shell.short_window {
                                t.layout.composer_menu_compact_max_height
                            } else {
                                t.layout.composer_menu_max_height
                            })
                            .min_h_0()
                            .overflow_y_scroll()
                            .child(panel(shell, false, cx)),
                    )
                    .into_any_element()
            })
            .unwrap_or_else(|_| gpui_kit::div().into_any_element())
        })
        .into_any_element()
}

fn is_dictating(activity: &VoiceActivity) -> bool {
    matches!(
        activity,
        VoiceActivity::OpeningMicrophone
            | VoiceActivity::AwaitingMicrophonePermission
            | VoiceActivity::Recording
            | VoiceActivity::Transcribing
    )
}

/// Voice feedback belongs to the active draft and playback controls stay in reach.
pub(crate) fn composer_status(shell: &Shell, cx: &Context<Shell>) -> Option<AnyElement> {
    let state = &shell.voice.state;
    // Pause, resume, and stop sit on the message being read. The composer
    // keeps the draft's language note and the recording strip.
    if state.activity == VoiceActivity::Idle
        && state.ready()
        && !state.detected_languages.is_empty()
        && state
            .recording_request
            .as_ref()
            .is_some_and(|(session, _)| *session == shell.state.session_id)
    {
        let label = format!(
            "Detected language · {}",
            state
                .detected_languages
                .iter()
                .map(|tag| sovra_core::models::UiLanguage::from_tag(tag)
                    .english_name()
                    .to_owned())
                .collect::<Vec<_>>()
                .join(", ")
        );
        return Some(
            gpui_kit::div()
                .id("voice-detected-language")
                .test_support()
                .aria_label(label.clone())
                .px(design::tokens(cx).space.small)
                .sovra_text(TextRole::Small, cx)
                .text_color(cx.theme().muted_foreground)
                .child(label)
                .into_any_element(),
        );
    }
    if !is_dictating(&state.activity) {
        return None;
    }
    let t = design::tokens(cx);
    let recording = state.activity == VoiceActivity::Recording;
    let description = match state.activity {
        VoiceActivity::Recording => {
            if state.input_level == 0 {
                "No sound yet"
            } else {
                "Listening"
            }
        }
        VoiceActivity::AwaitingMicrophonePermission => {
            "Allow microphone access in the system prompt"
        }
        VoiceActivity::Transcribing => "Writing your words…",
        VoiceActivity::OpeningMicrophone => "Opening microphone…",
        VoiceActivity::Idle
        | VoiceActivity::PreparingSpeech
        | VoiceActivity::Speaking
        | VoiceActivity::Paused => return None,
    };
    let mut row = h_flex()
        .id("voice-recording-strip")
        .test_support()
        .w_full()
        .min_w_0()
        .items_center()
        .gap(t.space.compact)
        .px(t.space.small);
    if recording {
        let mut wave = h_flex()
            .id("voice-input-level")
            .test_support()
            .aria_label(format!(
                "Microphone input level: {} percent",
                state.input_level
            ))
            .flex_shrink_0()
            .items_center()
            .h(t.chat.input_wave_height)
            .gap(t.chat.input_wave_gap);
        for (index, sample) in shell.voice.levels.iter().enumerate() {
            // Reduced motion retains a static shape and the readable input status.
            let level = if cx.reduce_motion() { 0 } else { *sample };
            let height = t.chat.input_wave_bar_min_height
                + (t.chat.input_wave_height - t.chat.input_wave_bar_min_height)
                    * (f32::from(level) / 100.);
            wave = wave.child(
                gpui_kit::div()
                    .id(("voice-wave-bar", index))
                    .test_support()
                    .w(t.chat.input_wave_bar_width)
                    .h(height)
                    .rounded_full()
                    .bg(if state.input_level == 0 {
                        cx.theme().muted_foreground
                    } else {
                        cx.theme().link
                    }),
            );
        }
        row = row.child(wave);
    } else {
        row = row.child(design::status_icon(IconName::LoaderCircle, |icon| icon));
    }
    row = row.child(
        gpui_kit::div()
            .id("voice-status")
            .test_support()
            .aria_label(description)
            .flex_1()
            .min_w_0()
            .sovra_text(TextRole::Small, cx)
            .text_color(cx.theme().muted_foreground)
            .child(description),
    );
    row = row.child(
        design::round_icon_button("voice-stop", t.chat.send_size)
            .ghost()
            .icon(IconName::X)
            .tooltip("Cancel recording")
            .accessibility_label("Cancel recording and keep draft")
            .on_click(cx.listener(|shell, _, _, cx| shell.voice_command(VoiceCommand::Cancel, cx))),
    );
    if recording {
        row = row.child(
            design::round_icon_button("voice-finish", t.chat.send_size)
                .ghost()
                .icon(IconName::Check)
                .tooltip("Finish recording")
                .accessibility_label("Finish recording and add words to draft")
                .on_click(cx.listener(|shell, _, _, cx| {
                    shell.voice_command(VoiceCommand::FinishRecording, cx);
                })),
        );
    }
    Some(row.into_any_element())
}

pub(crate) fn read_button(
    shell: &Shell,
    id: &str,
    index: usize,
    cx: &Context<Shell>,
) -> impl IntoElement + use<> {
    read_button_at(shell, id, index, "voice-read-message", cx)
}

pub(crate) fn read_button_at(
    _shell: &Shell,
    id: &str,
    index: usize,
    placement: &'static str,
    cx: &Context<Shell>,
) -> impl IntoElement + use<> {
    let id = id.to_owned();
    compact_icon(
        (placement, index),
        IconName::Play,
        "Read aloud",
        "Read this message aloud",
        cx,
    )
    .on_click(cx.listener(move |shell, _, _, cx| {
        if let Some(text) = crate::chat_view::message_words(&shell.state, &id) {
            shell.read_aloud(id.clone(), text, false, cx);
        }
    }))
    .map(design::in_sight)
}

/// Pause or resume, plus stop, while this message is the one being read.
pub(crate) fn message_transport(
    state: &VoiceState,
    message_id: &str,
    index: usize,
    ids: (&'static str, &'static str, &'static str),
    cx: &Context<Shell>,
) -> Vec<AnyElement> {
    if state.message_id.as_deref() != Some(message_id) {
        return Vec::new();
    }
    let (id, icon, label, command) = match state.activity {
        VoiceActivity::PreparingSpeech | VoiceActivity::Speaking => {
            (ids.0, IconName::Pause, "Pause reading", VoiceCommand::Pause)
        }
        VoiceActivity::Paused => (
            ids.1,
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
        transport_button((id, index), icon, label, command, cx).into_any_element(),
        transport_button(
            (ids.2, index),
            IconName::Square,
            "Stop reading",
            VoiceCommand::Stop,
            cx,
        )
        .into_any_element(),
    ]
}

pub(crate) fn closed_panel_notice(voice: &VoiceUi, cx: &gpui_kit::App) -> Option<AnyElement> {
    if voice.open || voice.state.activity != VoiceActivity::Idle {
        return None;
    }
    let notice = voice.state.notice.clone()?;
    Some(
        gpui_kit::div()
            .id("voice-notice")
            .test_support()
            .role(Role::Alert)
            .aria_label(notice.clone())
            .w_full()
            .min_w_0()
            .sovra_text(TextRole::Caption, cx)
            .child(notice)
            .into_any_element(),
    )
}

pub(crate) fn compact_icon(
    id: impl Into<gpui_kit::ElementId>,
    icon: IconName,
    tooltip: &'static str,
    label: &'static str,
    cx: &gpui_kit::App,
) -> Button {
    let t = design::tokens(cx);
    design::button(id, "", cx)
        .ghost()
        .xsmall()
        .child(Icon::new(icon).xsmall().text_color(t.text_secondary))
        .px(t.space.compact)
        .tooltip(tooltip)
        .accessibility_label(label)
}

fn transport_button(
    id: impl Into<gpui_kit::ElementId>,
    icon: IconName,
    label: &'static str,
    command: VoiceCommand,
    cx: &Context<Shell>,
) -> AnyElement {
    compact_icon(id, icon, label, label, cx)
        .on_click(cx.listener(move |shell, _, _, cx| {
            shell.voice_command(command.clone(), cx);
        }))
        .map(design::in_sight)
        .into_any_element()
}

pub(crate) fn panel(shell: &Shell, plugin: bool, cx: &Context<Shell>) -> AnyElement {
    let t = design::tokens(cx);
    let state = &shell.voice.state;
    let active = state.activity != VoiceActivity::Idle;
    let say = !plugin && shell.voice.say_panel != SayPanel::Inactive;
    // On Plugins the glass card already shows the title, summary and On/Off pill.
    // In chat the popover supplies the surface.
    let mut panel = v_flex()
        .id(if plugin {
            "voice-plugin"
        } else {
            "voice-panel"
        })
        .test_support()
        .w_full()
        .min_w_0()
        .gap(t.space.compact);
    if plugin {
        panel = panel.pt(t.space.compact);
    } else {
        let title = if say {
            "Read aloud"
        } else if state.microphone_issue.is_some() {
            "Microphone access"
        } else if state.installed {
            "Dictation"
        } else {
            "Add Voice"
        };
        let mut header = h_flex().w_full().items_center().gap(t.space.small).child(
            gpui_kit::div()
                .flex_1()
                .sovra_text(TextRole::Body, cx)
                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                .child(title),
        );
        if !active && state.download.is_none() {
            header = header.child(
                design::round_fill_button(
                    "voice-dismiss",
                    IconName::X,
                    t.cockpit.dismiss,
                    "Close voice controls",
                    cx,
                )
                .on_click(cx.listener(|shell, _, _, cx| {
                    shell.voice.open = false;
                    shell.voice.say_panel = SayPanel::Inactive;
                    cx.notify();
                })),
            );
        }
        panel = panel.child(header);
    }
    let description = if let Some((received, total)) = state.download {
        match state.setup_stage {
            VoiceSetupStage::Downloading => format!(
                "Downloading Voice… {} / {} MB",
                received / 1_000_000,
                total / 1_000_000
            ),
            VoiceSetupStage::Checking => "Checking download…".into(),
            VoiceSetupStage::Installing { completed, total } => format!(
                "Installing Voice… {completed} of {total} parts ready. This may take a minute."
            ),
        }
    } else if say && !state.installed {
        "Voice downloads about 370 MB once and needs 1.5 GB of free space. Reading happens on this computer afterwards.".into()
    } else if !state.installed {
        "Speak instead of typing and listen to messages. Downloads about 370 MB once; needs 1.5 GB free space. Works locally afterwards. Reading aloud uses an English voice.".into()
    } else {
        match state.activity {
            VoiceActivity::Idle => {
                if let Some(notice) = &state.notice {
                    notice.clone()
                } else if say && state.enabled {
                    "Paste text after /say to hear it aloud.".into()
                } else if state.enabled {
                    "Dictate into your draft.".into()
                } else {
                    "Voice is turned off. Your models are kept for next time.".into()
                }
            }
            VoiceActivity::OpeningMicrophone => "Opening microphone…".into(),
            VoiceActivity::AwaitingMicrophonePermission => {
                "Allow microphone access in the system prompt.".into()
            }
            VoiceActivity::Recording => {
                "Listening… Choose Finish when you're done (up to 2 minutes).".into()
            }
            VoiceActivity::Transcribing => {
                "Turning your recording into words… Your draft is safe.".into()
            }
            VoiceActivity::PreparingSpeech if say => "Preparing to read…".into(),
            VoiceActivity::Speaking if say => "Reading aloud…".into(),
            VoiceActivity::PreparingSpeech | VoiceActivity::Speaking => "Voice is on.".into(),
            VoiceActivity::Paused => "Reading paused.".into(),
        }
    };
    let status = gpui_kit::div()
        .id("voice-status")
        .test_support()
        .aria_label(description.clone())
        .flex_1()
        .min_w_0()
        .whitespace_normal()
        .sovra_text(TextRole::Caption, cx)
        .child(description);
    let mut status_row = h_flex()
        .w_full()
        .min_w_0()
        .items_center()
        .gap(t.space.compact)
        .child(status);
    if state.download.is_some()
        || matches!(
            state.activity,
            VoiceActivity::OpeningMicrophone
                | VoiceActivity::AwaitingMicrophonePermission
                | VoiceActivity::Transcribing
        )
    {
        status_row = status_row.child(design::status_icon(IconName::LoaderCircle, |icon| icon));
    }
    if plugin || say || !state.ready() || active || state.notice.is_some() || state.can_retry {
        panel = panel.child(status_row);
    }
    if let Some(notice) = &state.notice
        && (state.activity != VoiceActivity::Idle || !state.installed || state.download.is_some())
    {
        panel = panel.child(
            gpui_kit::div()
                .sovra_text(TextRole::Caption, cx)
                .child(notice.clone()),
        );
    }
    let mut actions = h_flex().w_full().flex_wrap().gap(t.space.compact);
    if state.download.is_some() || active {
        if state.activity == VoiceActivity::Recording {
            actions = actions.child(action(
                "voice-finish",
                "Finish",
                VoiceCommand::FinishRecording,
                cx,
            ));
        }
        if matches!(
            state.activity,
            VoiceActivity::Speaking | VoiceActivity::PreparingSpeech
        ) {
            actions = actions.child(action("voice-pause", "Pause", VoiceCommand::Pause, cx));
        }
        if state.activity == VoiceActivity::Paused {
            actions = actions.child(action("voice-resume", "Resume", VoiceCommand::Resume, cx));
        }
        actions = actions.child(action(
            "voice-stop",
            if state.download.is_some() {
                "Cancel setup"
            } else if matches!(
                state.activity,
                VoiceActivity::Recording
                    | VoiceActivity::OpeningMicrophone
                    | VoiceActivity::AwaitingMicrophonePermission
                    | VoiceActivity::Transcribing
            ) {
                "Cancel recording"
            } else {
                "Stop"
            },
            VoiceCommand::Stop,
            cx,
        ));
    } else if !say && state.microphone_issue.is_some() {
        if state.microphone_issue == Some(MicrophoneIssue::Denied) {
            actions = actions.child(action(
                "voice-permission-settings",
                "Open microphone settings",
                VoiceCommand::OpenMicrophoneSettings,
                cx,
            ));
        }
        actions = actions.child(
            design::button("voice-start", "Try again", cx)
                .on_click(cx.listener(|shell, _, _, cx| shell.start_dictation(cx))),
        );
    } else if state.can_retry {
        actions = actions.child(action(
            "voice-retry",
            "Retry",
            VoiceCommand::RetryTranscription,
            cx,
        ));
        actions = actions.child(action(
            "voice-discard",
            "Discard recording",
            VoiceCommand::Cancel,
            cx,
        ));
    } else if !state.installed {
        actions = actions.child(
            design::button("voice-install", "Download Voice", cx)
                .disabled(!state.supported)
                .on_click(cx.listener(move |shell, _, _, cx| {
                    if say
                        && shell
                            .voice
                            .selected_message
                            .as_ref()
                            .is_some_and(|(id, _)| id == SAY_PLAYBACK_ID)
                    {
                        shell.voice.say_panel = SayPanel::PlayAfterSetup;
                    }
                    shell.voice_command(VoiceCommand::Install, cx);
                })),
        );
        if !state.supported {
            panel = panel.child(gpui_kit::div().sovra_text(TextRole::Caption,cx).child("Voice supports Apple silicon and Intel Macs, and Windows and Linux on Intel or AMD computers."));
        }
    } else if !state.enabled {
        actions = actions.child(
            design::button("voice-enable", "Turn on Voice", cx).on_click(cx.listener(
                move |shell, _, _, cx| {
                    if say
                        && shell
                            .voice
                            .selected_message
                            .as_ref()
                            .is_some_and(|(id, _)| id == SAY_PLAYBACK_ID)
                    {
                        shell.voice.say_panel = SayPanel::PlayAfterSetup;
                    }
                    shell.voice_command(VoiceCommand::SetEnabled(true), cx);
                },
            )),
        );
    } else {
        if !say {
            actions = actions.child(
                design::primary_button("voice-start", "Record", cx)
                    .icon(IconName::Mic)
                    .on_click(cx.listener(|shell, _, _, cx| shell.start_dictation(cx))),
            );
        }
        if let Some((id, text)) = &shell.voice.selected_message {
            let (id, text) = (id.clone(), text.clone());
            actions = actions.child(
                design::button("voice-read-selected", "Read selected message", cx).on_click(
                    cx.listener(move |shell, _, _, cx| {
                        shell.read_aloud(id.clone(), text.clone(), true, cx);
                    }),
                ),
            );
        }
        if plugin {
            actions = actions.child(action(
                "voice-disable",
                "Turn off",
                VoiceCommand::SetEnabled(false),
                cx,
            ));
        }
    }
    if state.installed
        && !say
        && (plugin
            || matches!(
                state.activity,
                VoiceActivity::PreparingSpeech | VoiceActivity::Speaking | VoiceActivity::Paused
            ))
    {
        let next = match state.speed_percent {
            75 => 100,
            100 => 125,
            125 => 150,
            _ => 75,
        };
        actions = actions.child(
            action(
                "voice-speed",
                &format!("Speed: {}%", state.speed_percent),
                VoiceCommand::SetSpeed(next),
                cx,
            )
            .accessibility_label("Change reading speed for the next message"),
        );
    }
    if state.installed && (plugin || say) {
        let choices = if say {
            shell
                .skills
                .find("say-settings")
                .and_then(sovra_core::skills::Skill::reading_choices)
        } else {
            None
        }
        .unwrap_or_default();
        if say {
            actions = actions.children(choices.speeds.into_iter().map(|speed| {
                design::button(("say-speed", usize::from(speed)), format!("{speed}%"), cx)
                    .small()
                    .selected(speed == state.speed_percent)
                    .accessibility_label(format!("Set reading speed to {speed} percent"))
                    .on_click(cx.listener(move |shell, _, _, cx| {
                        shell.voice_command(VoiceCommand::SetSpeed(speed), cx);
                    }))
            }));
        }
        actions = actions.children(choices.voices.into_iter().map(|voice| {
            action(
                match voice {
                    ReadingVoice::Heart => "reading-voice-heart",
                    ReadingVoice::Bella => "reading-voice-bella",
                    ReadingVoice::Adam => "reading-voice-adam",
                },
                voice.label(),
                VoiceCommand::SetReadingVoice(voice),
                cx,
            )
            .selected(voice == state.reading_voice)
            .accessibility_label(format!("Use {} as the reading voice", voice.label()))
        }));
    }
    if plugin && !active && state.download.is_none() && (state.installed || state.notice.is_some())
    {
        actions = actions.child(
            design::button(
                "voice-remove",
                if shell.voice.remove_confirm {
                    "Confirm removal"
                } else if state.installed {
                    "Remove"
                } else {
                    "Remove downloads"
                },
                cx,
            )
            .on_click(cx.listener(|shell, _, _, cx| {
                if shell.voice.remove_confirm {
                    shell.voice_command(VoiceCommand::Remove, cx);
                    shell.voice.remove_confirm = false;
                } else {
                    shell.voice.remove_confirm = true;
                    shell.refresh(cx);
                }
            })),
        );
        if shell.voice.remove_confirm {
            actions = actions.child(
                design::button("voice-keep", "Keep Voice", cx)
                    .ghost()
                    .on_click(cx.listener(|shell, _, _, cx| {
                        shell.voice.remove_confirm = false;
                        shell.refresh(cx);
                    })),
            );
            panel = panel.child(gpui_kit::div().sovra_text(TextRole::Caption,cx).child(if state.can_retry { "Remove Voice and discard the kept recording? Messages and drafts stay. Voice will need downloading again." } else { "Remove downloaded voice files? Messages and drafts stay. Voice will need downloading again." }));
        }
    }
    panel.child(actions).into_any_element()
}

fn action(id: &'static str, label: &str, command: VoiceCommand, cx: &Context<Shell>) -> Button {
    design::button(id, label.to_owned(), cx)
        .accessibility_label(label.to_owned())
        .on_click(cx.listener(move |shell, _, _, cx| shell.voice_command(command.clone(), cx)))
}

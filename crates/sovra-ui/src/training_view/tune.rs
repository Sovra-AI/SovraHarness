//! Teach a real AI model: pick one of a few open chat models, one button
//! downloads it and teaches it from the text chosen above, then talk to the
//! result beside the original. The view only sends commands and shows the
//! runtime's snapshots.

use std::fmt::Write as _;

use super::{TrainingView, facts, parts, words};
use crate::design::{self, FitsPane as _, SovraStyled as _, Surface, TextRole};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Selectable as _, h_flex, input::Input, progress::Progress,
    switch::Switch, v_flex,
};
use gpui_kit::{
    Context, InteractiveElement as _, IntoElement, ParentElement as _, Role, SharedString,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, div,
};
use sovra_core::training::{
    SourceKind, TrainingCommand,
    tune::{
        DownloadStatus, Fit, ModelKey, Speaker, Talk, TaughtModel, TuneCommand, TunePhase,
        TunePlan, TuneSettings, estimate_ms, lessons_for_bytes, size_words,
    },
};

fn key_index(key: ModelKey) -> usize {
    ModelKey::ALL
        .iter()
        .position(|listed| *listed == key)
        .unwrap_or_default()
}

/// Element ids for each model on the list, which must be `'static`.
fn model_ids(key: ModelKey) -> [&'static str; 4] {
    match key {
        ModelKey::SmolSmall => [
            "tune-model-small",
            "tune-teach-small",
            "tune-remove-small",
            "tune-download-small",
        ],
        ModelKey::SmolMedium => [
            "tune-model-balanced",
            "tune-teach-balanced",
            "tune-remove-balanced",
            "tune-download-balanced",
        ],
        ModelKey::QwenHalf => [
            "tune-model-capable",
            "tune-teach-capable",
            "tune-remove-capable",
            "tune-download-capable",
        ],
    }
}

fn source_words(kind: SourceKind) -> &'static str {
    match kind {
        SourceKind::Sample => "the sample",
        SourceKind::Text => "pasted text",
        SourceKind::File => "a text file",
        SourceKind::Knowledge => "what you marked OK to train on",
    }
}

/// "How surprised" numbers: lower is better.
fn surprise(milli: Option<u32>) -> String {
    milli.map_or_else(|| "Not measured".to_owned(), words::loss)
}

impl TrainingView {
    fn tune_locked(&self) -> bool {
        self.pending || self.state.tune.busy()
    }

    fn send_tune(&mut self, command: TuneCommand, cx: &mut Context<Self>) {
        self.state.tune.error = None;
        self.local_tune_error = None;
        self.send(TrainingCommand::Tune(command), cx);
    }

    /// The taught model's name: the one typed below, or one that says what it is.
    fn tune_name(&self, key: ModelKey) -> String {
        match self.typed_name.as_deref().map(str::trim) {
            Some(name) if !name.is_empty() => name.chars().take(60).collect(),
            _ => format!("My {}", key.info().real_name),
        }
    }

    fn teach(&mut self, key: ModelKey, cx: &mut Context<Self>) {
        if self.tune_locked() {
            return;
        }
        let facts = facts(&self.state, &self.unknown_hardware, self.pasted);
        if let Some(problem) = self.form.source_problem(facts) {
            self.local_tune_error = Some(problem);
            cx.notify();
            return;
        }
        let text = self.text.clone();
        let source = match self.form.source(|| text.read(cx).value().to_string()) {
            Ok(source) => source,
            Err(problem) => {
                self.local_tune_error = Some(problem);
                cx.notify();
                return;
            }
        };
        let plan = TunePlan {
            model: key,
            source,
            name: self.tune_name(key),
            preset: self.form.last_preset,
        };
        let command = TuneCommand::Teach(Box::new(plan));
        match command.validate() {
            Ok(()) => self.send_tune(command, cx),
            Err(error) => {
                self.local_tune_error = Some(error.to_string());
                cx.notify();
            }
        }
    }

    pub(super) fn send_talk(&mut self, cx: &mut Context<Self>) {
        let Some(model) = self.tune.talking else {
            return;
        };
        if self.pending || self.state.tune.talk.as_ref().is_some_and(Talk::busy) {
            return;
        }
        let message = self.talk_input.read(cx).value().trim().to_owned();
        if message.is_empty() {
            return;
        }
        let command = TuneCommand::Talk {
            model,
            message,
            compare: self.tune.compare,
        };
        match command.validate() {
            Ok(()) => {
                self.tune.clear_talk = true;
                self.send_tune(command, cx);
            }
            Err(error) => {
                self.local_tune_error = Some(error.to_string());
                cx.notify();
            }
        }
    }

    fn download_line(key: ModelKey, status: DownloadStatus) -> Option<String> {
        let total = key.info().download_bytes();
        match status {
            DownloadStatus::Missing => None,
            DownloadStatus::Ready => Some("Downloaded and checked. Ready to teach.".into()),
            DownloadStatus::Checking => Some("Checking the download…".into()),
            DownloadStatus::Paused { received } => Some(format!(
                "Download paused at {} of {}. Press Continue to pick up where it stopped.",
                size_words(received),
                size_words(total)
            )),
            DownloadStatus::Downloading {
                received,
                bytes_per_second,
            } => {
                let speed = if bytes_per_second > 0 {
                    let left = total.saturating_sub(received) / bytes_per_second.max(1) * 1000;
                    format!(
                        " · {} a second · {} left",
                        size_words(bytes_per_second),
                        words::duration(left)
                    )
                } else {
                    String::new()
                };
                Some(format!(
                    "Downloading {} of {}{speed}",
                    size_words(received),
                    size_words(total)
                ))
            }
        }
    }

    fn model_choice(&self, key: ModelKey, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = design::tokens(cx);
        let info = key.info();
        let [row_id, teach_id, remove_id, _] = model_ids(key);
        let hardware = self
            .state
            .hardware
            .as_ref()
            .unwrap_or(&self.unknown_hardware);
        let facts = facts(&self.state, &self.unknown_hardware, self.pasted);
        let settings = TuneSettings::recommended(self.form.last_preset, hardware);
        let lessons = lessons_for_bytes(self.form.text_bytes(facts) as u64);
        let time = words::duration(estimate_ms(info, &settings, lessons, hardware));
        let status = self.state.tune.download(key);
        let fit = Fit::of(info, hardware);
        let download = if status.ready() {
            "Already downloaded".to_owned()
        } else {
            format!("{} download", size_words(info.download_bytes()))
        };
        let summary = format!(
            "{download} · about {time} to teach on this computer · {}",
            info.licence.plain_words
        );
        let running_here = self
            .state
            .tune
            .run
            .as_ref()
            .is_some_and(|run| run.model == Some(key) && run.phase.busy());
        let label = if status.ready() {
            "Teach this model"
        } else if matches!(status, DownloadStatus::Paused { .. }) {
            "Continue download and teach"
        } else {
            "Download and teach"
        };
        let problem = self.form.source_problem(facts);
        let mut row = v_flex()
            .prefer_width(t.layout.card_min_width)
            .min_w_0()
            .gap(t.space.small)
            .p(t.space.medium)
            .sovra_surface(Surface::Subtle, cx)
            .child(parts::heading(
                SharedString::from(format!("{row_id}-title")),
                info.title,
                cx,
            ))
            .child(parts::labelled_caption(
                SharedString::from(format!("{row_id}-maker")),
                format!("{} by {}", info.real_name, info.maker),
                cx,
            ))
            .child(parts::labelled_body(
                SharedString::from(format!("{row_id}-desc")),
                info.summary,
                cx,
            ))
            .child(parts::labelled_caption(
                SharedString::from(format!("{row_id}-summary")),
                summary,
                cx,
            ))
            .child(parts::labelled_caption(
                SharedString::from(format!("{row_id}-fit")),
                fit.plain_words(),
                cx,
            ));
        if let Some(line) = Self::download_line(key, status) {
            row = row.child(parts::status(model_ids(key)[3], line, cx));
        }
        if let DownloadStatus::Downloading { received, .. } = status {
            let percent = received.saturating_mul(100) / info.download_bytes().max(1);
            row = row.child(
                Progress::new(("tune-download-progress", key_index(key)))
                    .accessibility_label(format!("{} downloaded: {percent} percent", info.title))
                    .value(f32::from(u8::try_from(percent.min(100)).unwrap_or(100))),
            );
        }
        let mut actions = h_flex().min_w_0().flex_wrap().gap(t.space.small).child(
            design::button(teach_id, label, cx)
                .accessibility_label(format!("{label}: {}", info.title))
                .disabled(
                    self.tune_locked()
                        || problem.is_some()
                        || fit == Fit::TooLarge
                        || self
                            .state
                            .tune
                            .run
                            .as_ref()
                            .is_some_and(|run| run.phase == TunePhase::Paused),
                )
                .on_click(cx.listener(move |view, _, _, cx| view.teach(key, cx))),
        );
        if status.active() {
            actions = actions
                .child(
                    design::button(("tune-download-pause", key_index(key)), "Pause", cx)
                        .accessibility_label(format!("Pause downloading {}", info.title))
                        .disabled(self.pending)
                        .on_click(cx.listener(|view, _, _, cx| {
                            view.send_tune(TuneCommand::PauseDownload, cx);
                        })),
                )
                .child(
                    design::button(("tune-download-cancel", key_index(key)), "Cancel", cx)
                        .accessibility_label(format!("Cancel downloading {}", info.title))
                        .disabled(self.pending)
                        .on_click(cx.listener(move |view, _, _, cx| {
                            view.send_tune(TuneCommand::CancelDownload(key), cx);
                        })),
                );
        } else if matches!(status, DownloadStatus::Paused { .. }) {
            actions = actions.child(
                design::button(
                    ("tune-download-cancel", key_index(key)),
                    "Delete what arrived",
                    cx,
                )
                .accessibility_label(format!("Delete the paused download of {}", info.title))
                .disabled(self.tune_locked())
                .on_click(cx.listener(move |view, _, _, cx| {
                    view.send_tune(TuneCommand::CancelDownload(key), cx);
                })),
            );
        }
        if status.ready() && !running_here {
            if self.tune.confirm_remove == Some(key) {
                actions = actions
                    .child(
                        design::button(remove_id, "Yes, remove the download", cx)
                            .accessibility_label(format!(
                                "Yes, remove the download of {}",
                                info.title
                            ))
                            .disabled(self.tune_locked())
                            .on_click(cx.listener(move |view, _, _, cx| {
                                view.tune.confirm_remove = None;
                                view.send_tune(TuneCommand::RemoveDownload(key), cx);
                            })),
                    )
                    .child(
                        design::button(("tune-remove-keep", key_index(key)), "Keep it", cx)
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.tune.confirm_remove = None;
                                cx.notify();
                            })),
                    );
            } else {
                actions = actions.child(
                    design::button(remove_id, "Remove download", cx)
                        .accessibility_label(format!("Remove the download of {}", info.title))
                        .disabled(self.tune_locked())
                        .on_click(cx.listener(move |view, _, _, cx| {
                            view.tune.confirm_remove = Some(key);
                            cx.notify();
                        })),
                );
            }
        }
        row = row.child(actions);
        if self.tune.confirm_remove == Some(key) {
            row = row.child(parts::caption(
                format!(
                    "This frees {} of disk space. Your taught models are kept, and the AI model downloads again when you use one.",
                    size_words(info.download_bytes())
                ),
                cx,
            ));
        }
        row.id(row_id).test_support()
    }

    pub(super) fn tune_card(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = design::tokens(cx);
        let tune = &self.state.tune;
        let mut card = parts::card(self.compact(), cx)
            .child(parts::heading(
                "tune-card-title",
                "Teach a real AI model",
                cx,
            ))
            .child(parts::body(
                "Start from a real chat AI model that others have made and published openly, and teach it from the text you chose above. Sovra downloads it once from Hugging Face, checks every file, and keeps it on this computer. It learns on this computer only, and your text never leaves it.",
                cx,
            ))
            .child(parts::caption(
                "Only a small helper on top of the AI model learns, so the AI model itself never changes and your taught version is a small file. Nothing downloaded is ever run as a program.",
                cx,
            ));
        if let Some(notice) = &tune.notice {
            card = card.child(parts::status("tune-notice", notice.clone(), cx));
        }
        if let Some(error) = self.local_tune_error.as_ref().or(tune.error.as_ref()) {
            card = card.child(parts::alert("tune-error", error.clone(), cx));
        }
        let facts = facts(&self.state, &self.unknown_hardware, self.pasted);
        if let Some(problem) = self.form.source_problem(facts) {
            card = card.child(parts::caption(
                format!("First choose what it should learn: {problem}"),
                cx,
            ));
        }
        let mut choices = h_flex()
            .w_full()
            .min_w_0()
            .flex_wrap()
            .items_stretch()
            .gap(t.space.small);
        for key in ModelKey::ALL {
            choices = choices.child(self.model_choice(key, cx));
        }
        card = card.child(choices);
        if let Some(free) = tune.free_disk_bytes {
            card = card.child(parts::caption(
                format!("{} free on this computer's disk.", size_words(free)),
                cx,
            ));
        }
        card.id("tune-card").test_support()
    }

    fn tune_phase_words(phase: TunePhase) -> &'static str {
        match phase {
            TunePhase::Downloading => "Waiting for the download",
            TunePhase::Preparing => "Opening the AI model and measuring it before it learns…",
            TunePhase::Running => "Learning",
            TunePhase::Pausing => "Finishing this step…",
            TunePhase::Paused => "Paused. Everything so far is saved",
            TunePhase::Finishing => "Measuring and saving…",
            TunePhase::Complete => "Finished. Your taught model is ready below",
        }
    }

    pub(super) fn tune_run_card(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let run = self.state.tune.run.as_ref()?;
        let t = design::tokens(cx);
        let key = run.model?;
        let info = key.info();
        let phase = run.phase;
        let steps = format!(
            "{} of {}",
            words::count(run.step.into()),
            words::count(run.total_steps.into())
        );
        let mut status = format!("{} · step {steps}.", Self::tune_phase_words(phase));
        if phase == TunePhase::Downloading {
            status = match Self::download_line(key, self.state.tune.download(key)) {
                Some(line) => format!("Waiting for the download. {line}"),
                None => "Waiting for the download.".to_owned(),
            };
        }
        let complete = phase == TunePhase::Complete;
        let speed = if run.tokens_per_second > 0 {
            format!(
                "{} pieces of text a second",
                words::count(run.tokens_per_second.into())
            )
        } else if complete {
            "Done".to_owned()
        } else {
            "Measuring…".to_owned()
        };
        let left = match run.eta_ms {
            _ if complete => "Done".to_owned(),
            Some(ms) => words::duration(ms),
            None => "Measuring…".to_owned(),
        };
        let source = run
            .source
            .as_ref()
            .map_or("your text", |source| source_words(source.kind));
        let mut card = parts::card(self.compact(), cx)
            .child(parts::heading(
                "tune-run-title",
                format!("Teaching {}", run.name),
                cx,
            ))
            .child(parts::caption(
                format!(
                    "{} ({}), learning from {source}.",
                    info.title, info.real_name
                ),
                cx,
            ))
            .child(parts::status("tune-status", status.clone(), cx))
            .child(
                Progress::new("tune-progress")
                    .accessibility_label(status)
                    .loading(matches!(phase, TunePhase::Preparing | TunePhase::Finishing))
                    .value(f32::from(run.percent())),
            )
            .child(self.chart(("tune-chart", "tune-loss-chart"), &run.chart, cx));
        let mut legend = h_flex()
            .min_w_0()
            .flex_wrap()
            .gap(t.space.medium)
            .child(Self::legend("Learning", cx.theme().chart_1, cx));
        if run
            .chart
            .iter()
            .any(|point| point.check_loss_milli.is_some())
        {
            legend = legend.child(Self::legend(
                "Check, on text it has not learned from",
                cx.theme().chart_2,
                cx,
            ));
        }
        card = card.child(legend).child(
            h_flex()
                .w_full()
                .min_w_0()
                .flex_wrap()
                .items_stretch()
                .gap(t.space.small)
                .child(parts::tile("tune-tile-step", "Step", steps, cx))
                .child(parts::tile("tune-tile-speed", "Speed", speed, cx))
                .child(parts::tile("tune-tile-time", "Time left", left, cx))
                .child(parts::tile(
                    "tune-tile-before",
                    "Before teaching",
                    surprise(run.check_before_milli),
                    cx,
                ))
                .child(parts::tile(
                    "tune-tile-now",
                    if complete { "After teaching" } else { "Now" },
                    surprise(run.check_now_milli),
                    cx,
                )),
        );
        card = card.child(parts::caption(
            "Before and after measure how surprised the AI model is by parts of your text it never learned from. Lower is better: a drop means it is picking up your text.",
            cx,
        ));
        let actions = h_flex()
            .min_w_0()
            .flex_wrap()
            .gap(t.space.small)
            .child(
                design::button("tune-pause", "Pause", cx)
                    .disabled(
                        self.pending || !matches!(phase, TunePhase::Running | TunePhase::Preparing),
                    )
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.send_tune(TuneCommand::Pause, cx);
                    })),
            )
            .child(
                design::button("tune-resume", "Continue", cx)
                    .disabled(
                        self.pending
                            || !(phase == TunePhase::Paused
                                || (phase == TunePhase::Downloading
                                    && !self.state.tune.download(key).active())),
                    )
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.send_tune(TuneCommand::Resume, cx);
                    })),
            )
            .child(
                design::button("tune-stop", "Finish now and keep what it learned", cx)
                    .disabled(
                        self.pending
                            || !matches!(
                                phase,
                                TunePhase::Running | TunePhase::Paused | TunePhase::Pausing
                            ),
                    )
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.send_tune(TuneCommand::Stop, cx);
                    })),
            );
        // The way out of a paused run that can neither continue nor finish
        // (its saved files went missing, say). It throws work away, so it asks twice.
        let confirming = self.tune.confirm_discard && phase == TunePhase::Paused;
        let actions = if confirming {
            actions
                .child(
                    design::button("tune-discard", "Yes, start over", cx)
                        .accessibility_label("Yes, remove this teaching run and start over")
                        .disabled(self.pending)
                        .on_click(cx.listener(|view, _, _, cx| {
                            view.tune.confirm_discard = false;
                            view.send_tune(TuneCommand::Discard, cx);
                        })),
                )
                .child(
                    design::button("tune-discard-keep", "Keep this run", cx).on_click(cx.listener(
                        |view, _, _, cx| {
                            view.tune.confirm_discard = false;
                            cx.notify();
                        },
                    )),
                )
        } else if phase == TunePhase::Paused {
            actions.child(
                design::button("tune-discard", "Start over", cx)
                    .accessibility_label("Remove this paused teaching run and start over")
                    .disabled(self.pending)
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.tune.confirm_discard = true;
                        cx.notify();
                    })),
            )
        } else {
            actions
        };
        let card = if confirming {
            card.child(actions).child(parts::caption(
                "This removes the paused run and what it has learned so far. Models you already taught are kept. To keep what this run learned, choose Finish now instead.",
                cx,
            ))
        } else {
            card.child(actions)
        };
        Some(
            card
                .child(parts::caption(
                    "Pausing or closing Sovra keeps everything learned so far; Continue picks up from there. Teaching gives way while you chat.",
                    cx,
                ))
                .id("tune-run")
                .test_support(),
        )
    }

    fn taught_row(
        &self,
        index: usize,
        model: &TaughtModel,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let t = design::tokens(cx);
        let card = &model.card;
        let id = model.id;
        let base = card.base.info();
        let mut facts = format!(
            "Taught on {} · from {} · {} of {} steps · {}",
            base.title,
            source_words(card.source.kind),
            words::count(card.steps.into()),
            words::count(card.total_steps.into()),
            words::file_size(model.bytes)
        );
        if let (Some(before), Some(after)) = (card.check_before_milli, card.check_after_milli) {
            let _ = write!(
                facts,
                " · surprise {} before, {} after",
                words::loss(before),
                words::loss(after)
            );
        }
        let open = self.tune.talking == Some(id);
        let mut row = v_flex()
            .w_full()
            .min_w_0()
            .gap(t.space.small)
            .p(t.space.small)
            .sovra_surface(Surface::Subtle, cx)
            .child(
                div()
                    .id(("tune-taught-name", index))
                    .test_support()
                    .aria_label(card.name.clone())
                    .min_w_0()
                    .whitespace_normal()
                    .sovra_text(TextRole::Body, cx)
                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    .child(card.name.clone()),
            )
            .child(parts::labelled_caption(
                ("tune-taught-facts", index),
                facts,
                cx,
            ))
            .child(
                h_flex().min_w_0().flex_wrap().gap(t.space.small).child(
                    design::button(("tune-talk-open", index), "Talk to it", cx)
                        .accessibility_label(format!("Talk to {}", card.name))
                        .selected(open)
                        .toggled(open)
                        .on_click(cx.listener(move |view, _, _, cx| {
                            view.tune.talking = if view.tune.talking == Some(id) {
                                None
                            } else {
                                Some(id)
                            };
                            cx.notify();
                        })),
                ),
            );
        if open {
            row = row.child(self.talk_panel(model, cx));
        }
        row.id(("tune-taught", index)).test_support()
    }

    fn talk_panel(&self, model: &TaughtModel, cx: &mut Context<Self>) -> gpui_kit::Div {
        let t = design::tokens(cx);
        let key = model.card.base;
        let id = model.id;
        let panel = v_flex().w_full().min_w_0().gap(t.space.small);
        if !self.state.tune.download(key).ready() {
            let downloading = self.state.tune.download(key).active();
            return panel
                .child(parts::labelled_caption(
                    "tune-talk-needs-download",
                    format!(
                        "To talk to it, the AI model it was taught on ({}, {}) needs to be on this computer.",
                        key.info().title,
                        size_words(key.info().download_bytes())
                    ),
                    cx,
                ))
                .child(
                    design::button("tune-talk-download", "Download", cx)
                        .disabled(self.tune_locked() || downloading)
                        .on_click(cx.listener(move |view, _, _, cx| {
                            view.send_tune(TuneCommand::Download(key), cx);
                        })),
                );
        }
        let talk = self
            .state
            .tune
            .talk
            .as_ref()
            .filter(|talk| talk.model == id);
        let busy = self.pending || talk.is_some_and(Talk::busy);
        // Each new turn and the reply being written are the last lines.
        let transcript = self
            .talk_end
            .attach(
                v_flex()
                    .id("tune-talk-transcript")
                    .test_support()
                    .role(Role::Log),
                cx,
            )
            .w_full()
            .min_w_0()
            .max_h(t.training.sample_max_height)
            .overflow_y_scroll();
        // The rows keep room above and below themselves. Inside one column
        // that room is part of what scrolls, so the end is the end.
        let mut lines = v_flex().w_full().min_w_0();
        // A narrow card has no room for a column of marks: there the small
        // mark stands in the caption's line and the words take the width.
        let compact = self.compact();
        let mark_size = if compact {
            design::AvatarSize::Line
        } else {
            design::AvatarSize::Reply
        };
        let name = model.card.name.clone();
        match talk {
            Some(talk) if !talk.turns.is_empty() => {
                for (index, turn) in talk.turns.iter().enumerate() {
                    let text = if turn.text.is_empty() {
                        "Writing…".to_owned()
                    } else {
                        turn.text.clone()
                    };
                    let turn = match turn.speaker {
                        // The person's own words: the drawing's bubble at the far side.
                        Speaker::Person => div()
                            .id(("tune-talk-turn", index))
                            .test_support()
                            .aria_label(format!("You: {text}"))
                            .flex_shrink_0()
                            .w_full()
                            .min_w_0()
                            .child(design::own_bubble(("tune-talk-said", index), text).caption(
                                design::caption(
                                    ("tune-talk-said-to", index),
                                    "",
                                    format!("You to {name}"),
                                    cx,
                                ),
                            )),
                        // What the taught model wrote: its mark, its name over
                        // the words, and no ground of its own.
                        Speaker::Model => {
                            let says = format!("{name}: {text}");
                            let mark = design::avatar(("tune-talk-mark", index), None, mark_size)
                                .label(name.clone());
                            let caption = design::caption(
                                ("tune-talk-by", index),
                                name.clone(),
                                key.info().title,
                                cx,
                            );
                            let words = div().w_full().min_w_0().whitespace_normal().child(text);
                            let row = if compact {
                                design::reply_row_compact(mark, caption, words, cx)
                            } else {
                                design::reply_row(mark, caption, words, cx)
                            };
                            row.id(("tune-talk-turn", index))
                                .test_support()
                                .aria_label(says)
                                .flex_shrink_0()
                        }
                    };
                    lines = lines.child(turn);
                }
                if talk.compare {
                    let original = match &talk.original {
                        Some(text) if !text.is_empty() => text.clone(),
                        Some(_) if talk.original_replying => "Writing…".to_owned(),
                        None if talk.original_replying => "Waiting for its turn…".to_owned(),
                        Some(_) | None => "It did not answer.".to_owned(),
                    };
                    // A second reply under the taught one, in the quieter
                    // colour, so the taught answer stays the one in front.
                    let says = format!("The original AI model: {original}");
                    let mark =
                        design::avatar("tune-talk-original-mark", Some("original"), mark_size)
                            .label(key.info().real_name);
                    let caption = design::caption(
                        "tune-talk-original-by",
                        key.info().real_name,
                        "before teaching, to the same message",
                        cx,
                    );
                    let words = div()
                        .w_full()
                        .min_w_0()
                        .whitespace_normal()
                        .text_color(t.text_secondary)
                        .child(original);
                    let row = if compact {
                        design::reply_row_compact(mark, caption, words, cx)
                    } else {
                        design::reply_row(mark, caption, words, cx)
                    };
                    lines = lines.child(
                        row.id("tune-talk-original")
                            .test_support()
                            .role(Role::Status)
                            .aria_label(says)
                            .flex_shrink_0(),
                    );
                }
            }
            _ => {
                lines = lines.child(parts::labelled_caption(
                    "tune-talk-empty",
                    "Ask it something about the text it learned from. Replies are written on this computer, so they take a few seconds.",
                    cx,
                ));
            }
        }
        let transcript = transcript.child(lines);
        let replying = talk.is_some_and(Talk::busy);
        let ready = !busy && !self.talk_input.read(cx).value().trim().is_empty();
        // The drawing's message box: who the words go to, the words, and the
        // round arrow, which is the round Stop while a reply is being written.
        let chip = design::message_chip(
            "tune-talk-to",
            design::ChipKind::To,
            Some("To"),
            name.clone(),
            cx,
        );
        let end = if replying {
            design::round_fill_button(
                "tune-talk-stop",
                gpui_kit::assets::IconName::Square,
                t.chat.send_size,
                "Stop",
                cx,
            )
            .on_click(cx.listener(|view, _, _, cx| {
                view.send_tune(TuneCommand::StopReply, cx);
            }))
        } else {
            design::send_button("tune-talk-send", ready, cx)
                .accessibility_label("Send")
                .tooltip("Send")
                .on_click(cx.listener(|view, _, _, cx| view.send_talk(cx)))
        };
        let mut pill = design::message_pill(
            "tune-talk-box",
            self.tune.talk_keys == super::Keys::InTalkBox,
            cx,
        );
        let mut above = None;
        if compact {
            above = Some(h_flex().w_full().min_w_0().child(chip));
        } else {
            // The name gives way at half the box, so the words keep room.
            pill = pill.child(
                h_flex()
                    .flex_shrink(1.)
                    .min_w_0()
                    .max_w(gpui_kit::relative(0.5))
                    .child(chip),
            );
        }
        let pill = pill
            .child(
                div().flex_1().min_w_0().child(
                    Input::new(&self.talk_input)
                        .id("tune-talk-input")
                        .aria_label(format!("Message to {name}"))
                        .disabled(busy)
                        .appearance(false)
                        .bordered(false),
                ),
            )
            .child(end);
        panel
            .child(transcript)
            .children(above)
            .child(pill)
            // What is beside the talk stands in one quiet row under the box.
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .flex_wrap()
                    .items_center()
                    .gap(t.space.small)
                    .child(
                        Switch::new("tune-compare")
                            .checked(self.tune.compare)
                            .label("Compare")
                            .accessibility_label(if self.tune.compare {
                                "Compare with the original AI model: on"
                            } else {
                                "Compare with the original AI model: off"
                            })
                            .disabled(busy)
                            .on_click(cx.listener(|view, checked: &bool, _, cx| {
                                view.tune.compare = *checked;
                                cx.notify();
                            })),
                    )
                    .child(
                        design::text_button("tune-talk-new", "New conversation", cx)
                            .disabled(busy || talk.is_none_or(|talk| talk.turns.is_empty()))
                            .on_click(cx.listener(move |view, _, _, cx| {
                                view.send_tune(TuneCommand::NewConversation(id), cx);
                            })),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .whitespace_normal()
                    .sovra_text(TextRole::Small, cx)
                    .text_color(t.text_secondary)
                    .child("With Compare on, the AI model as it was before teaching answers each message too, so you can see what it learned."),
            )
    }

    pub(super) fn taught_card(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let mut card = parts::card(self.compact(), cx).child(parts::heading(
            "tune-taught-title",
            "Your taught AI models",
            cx,
        ));
        if self.state.tune.taught.is_empty() {
            card = card.child(parts::status(
                "tune-taught-empty",
                "AI models you teach appear here, ready to talk to.",
                cx,
            ));
        } else {
            card = card.child(parts::caption(
                "Each one is kept until you remove its file yourself. Talking to one only writes text.",
                cx,
            ));
        }
        for (index, model) in self.state.tune.taught.iter().enumerate() {
            card = card.child(self.taught_row(index, model, cx));
        }
        card.id("tune-taught").test_support()
    }
}

//! Artifacts page: everything the user kept from Sovra and their team.
//!
//! The library lives in [`sovra_core::WorkspaceState::artifacts`] (the shell
//! folds `Event::Artifacts`); this view owns only what is on screen — the
//! filter, the open artifact and its edit form — and changes the library
//! through `Command::Artifacts`. Kinds come from `sovra_core::artifacts::KINDS`,
//! so a new kind needs only an icon here.
//!
//! When this computer is in a group, the page also lists what the group shared
//! (read from the shell's `GroupsView`), offers **Share with my group** on saved
//! artifacts and **Keep a copy** on shared ones. Which saved artifact belongs to
//! which shared one is decided by `sovra_core::group::sharing_state`.

mod projects;
use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Selectable as _, Sizable as _,
    button::ButtonVariants as _,
    h_flex,
    input::{Input, InputEvent, InputState, Textarea, TextareaState},
    v_flex,
};
use gpui_kit::{
    AppContext as _, ClickEvent, ClipboardItem, Context, Entity, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, StatefulInteractiveElement as _, Styled as _,
    Subscription, Task, TestSupportExt as _, WeakEntity, Window, div, prelude::FluentBuilder as _,
};
use sovra_core::artifacts::library::Section;
use sovra_core::artifacts::{
    Artifact, ArtifactCommand, ArtifactDraft, ArtifactEvent, ArtifactFilter, ArtifactKind,
    ArtifactSort, ArtifactSource, KINDS, source_card_lines,
};
use sovra_core::group::{
    DetailStatus, GroupCommand, OpHash, SharedArtifact, SharingState, check_artifact, lineage_ids,
    sharing_state,
};
use sovra_core::workflows::{Definition, Sentence, WorkflowId, sentences};
use sovra_core::{Command, LocalZone, Timestamp, format_relative_time};

use crate::RuntimeClient;
use crate::design::{self, FitsPane as _, SovraStyled as _, Surface, TextRole};
use crate::shell::Shell;
use crate::workflow_panel::WorkflowApps;

/// The icon for a kind's semantic key (`KindInfo::icon`).
pub(crate) fn kind_icon(kind: ArtifactKind) -> IconName {
    match kind {
        ArtifactKind::Document => IconName::FileText,
        ArtifactKind::Checklist => IconName::ListChecks,
        ArtifactKind::Table => IconName::Table,
        ArtifactKind::Code | ArtifactKind::Project => IconName::Code,
        ArtifactKind::Diagram => IconName::Workflow,
        ArtifactKind::Webpage => IconName::Globe,
        ArtifactKind::Picture => IconName::Image,
        ArtifactKind::Data => IconName::Braces,
        ArtifactKind::Note => IconName::StickyNote,
        ArtifactKind::Screen => IconName::AppWindow,
        ArtifactKind::Workflow => IconName::Route,
    }
}

/// A library filter chip. Compact height, and one shared wrapping row, so the
/// controls do not stack into full-width bars above the saved work.
fn library_control(
    id: impl Into<gpui_kit::ElementId>,
    label: impl Into<gpui_kit::SharedString>,
    cx: &gpui_kit::App,
) -> gpui_kit::component::button::Button {
    let height = design::tokens(cx).layout.compact_control_height;
    design::button(id, label, cx).small().min_h(height)
}

/// Bounds a reading label using the same limit as [`sovra_core::development::LabelBudget`].
fn bounded_reading(content: &str) -> String {
    let limit = sovra_core::development::MAX_READING_CHARS;
    match content.char_indices().nth(limit) {
        Some((end, _)) => {
            let mut out = content[..end].to_owned();
            out.push(sovra_core::development::CUT_MARK);
            out
        }
        None => content.to_owned(),
    }
}

/// The first words of a shared piece of writing, on one line.
/// Code and web pages use `source_card_lines` instead.
///
/// Reads only as far as it needs: the rest of a long piece is never touched.
fn snippet(content: &str) -> String {
    const LIMIT: usize = 160;
    let mut out = String::new();
    let mut taken = 0;
    'words: for word in content.split_whitespace() {
        if !out.is_empty() {
            if taken == LIMIT {
                break;
            }
            out.push(' ');
            taken += 1;
        }
        for c in word.chars() {
            if taken == LIMIT {
                break 'words;
            }
            out.push(c);
            taken += 1;
        }
    }
    out
}

/// What a card shows under its caption. Source stays text; nothing is run.
enum CardBlurb {
    Sentence(String),
    Source {
        lines: Vec<String>,
        language: String,
    },
}

/// What a workflow's sentences are written with: the apps it can use, and the person's
/// time zone, for a moment a **Wait** names.
#[derive(Debug, Clone)]
struct ReadAs {
    apps: Rc<WorkflowApps>,
    zone: LocalZone,
}

impl ReadAs {
    fn of(shell: &Shell) -> Self {
        Self {
            apps: shell.workflow_apps.clone(),
            zone: shell.workspace().local_zone_or_utc(),
        }
    }
}

/// A saved workflow as its steps read, the way its own page says them. `None`
/// for every other kind, and for a workflow Sovra cannot read: that one shows
/// the text it was saved as.
fn workflow_sentences(
    kind: ArtifactKind,
    content: &str,
    read_as: &ReadAs,
) -> Option<Vec<Sentence>> {
    if kind != ArtifactKind::Workflow {
        return None;
    }
    let definition = Definition::from_json(content).ok()?;
    Some(sentences(
        &definition,
        read_as.apps.actions(),
        &read_as.zone,
    ))
}

/// `sentence` is only asked for when the card shows words, not source.
fn card_blurb(
    kind: ArtifactKind,
    language: &str,
    content: &str,
    read_as: &ReadAs,
    sentence: impl FnOnce() -> String,
) -> CardBlurb {
    if let Some(steps) = workflow_sentences(kind, content, read_as) {
        let steps: Vec<String> = steps.into_iter().map(|step| step.text).collect();
        return CardBlurb::Sentence(snippet(&steps.join(" ")));
    }
    if kind.previews_as_source() {
        let lines = source_card_lines(content);
        if !lines.is_empty() {
            return CardBlurb::Source {
                lines,
                language: language.to_owned(),
            };
        }
    }
    CardBlurb::Sentence(sentence())
}

fn blurb_name(blurb: &CardBlurb) -> String {
    match blurb {
        CardBlurb::Sentence(sentence) => sentence.clone(),
        CardBlurb::Source { lines, .. } => lines.join("\n"),
    }
}

/// One source line, coloured when the highlighter named spans on it.
fn source_line_row(
    line: &str,
    line_start: usize,
    styles: &[(std::ops::Range<usize>, gpui_kit::HighlightStyle)],
    mono: &gpui_kit::SharedString,
    mono_size: gpui_kit::Pixels,
    ink: gpui_kit::Hsla,
) -> gpui_kit::Div {
    let line_end = line_start + line.len();
    let mut runs: Vec<(String, gpui_kit::Hsla)> = Vec::new();
    let mut cursor = line_start;
    // Spans come in reading order, so a line starts at the first span that ends
    // after its start and stops at the first that begins past its end: each line
    // looks at its own spans, not at the whole file's.
    let first = styles.partition_point(|(range, _)| range.end <= line_start);
    for (range, style) in &styles[first..] {
        if range.start >= line_end {
            break;
        }
        if range.end <= cursor {
            continue;
        }
        let start = range.start.max(cursor);
        let end = range.end.min(line_end);
        if start > cursor
            && let Some(text) = line.get(cursor - line_start..start - line_start)
            && !text.is_empty()
        {
            runs.push((text.to_owned(), ink));
        }
        if let Some(text) = line.get(start - line_start..end - line_start)
            && !text.is_empty()
        {
            runs.push((text.to_owned(), style.color.unwrap_or(ink)));
        }
        cursor = end;
    }
    if cursor < line_end
        && let Some(text) = line.get(cursor - line_start..)
        && !text.is_empty()
    {
        runs.push((text.to_owned(), ink));
    }
    if runs.is_empty() {
        runs.push((line.to_owned(), ink));
    }
    h_flex()
        .w_full()
        .min_w_0()
        .overflow_hidden()
        .flex_nowrap()
        .children(runs.into_iter().map(|(text, color)| {
            div()
                .flex_shrink_0()
                .whitespace_nowrap()
                .font_family(mono.clone())
                .text_size(mono_size)
                .text_color(color)
                .child(text)
        }))
}

/// Ordinary writing. Letters, notes, lists, and tables stay unfenced.
fn reading_text(id: impl Into<gpui_kit::ElementId>, markdown: String) -> gpui_kit::base::TextView {
    gpui_kit::base::TextView::markdown(id, markdown)
        .selectable(true)
        .w_full()
}

/// Source for an open piece, one line per row, coloured when the language is known.
///
/// A nested text view in this page never asks its code block to highlight, so
/// the colours would not reach the screen. These runs are the highlight.
pub(crate) fn coloured_source(
    language: &str,
    content: &str,
    cx: &gpui_kit::App,
) -> gpui_kit::AnyElement {
    let t = design::tokens(cx);
    let mono = cx.theme().mono_font_family.clone();
    let mono_size = cx.theme().mono_font_size;
    let ink = cx.theme().foreground;
    // The parse behind this is kept by `artifact_highlight`; only colours are
    // worked out per draw.
    let styles = crate::artifact_highlight::highlight_code(
        language,
        content,
        cx.theme().highlight_theme.as_ref(),
    );
    let colored = styles.iter().any(|(_, style)| style.color.is_some());
    let lines: Vec<&str> = content.split('\n').collect();
    let mut offset = 0usize;
    let mut rows = Vec::with_capacity(lines.len());
    for (index, line) in lines.iter().enumerate() {
        let row = if colored {
            source_line_row(line, offset, &styles, &mono, mono_size, ink)
        } else {
            div()
                .w_full()
                .min_w_0()
                .overflow_hidden()
                .font_family(mono.clone())
                .text_size(mono_size)
                .text_color(ink)
                .whitespace_nowrap()
                .child((*line).to_owned())
        };
        rows.push(row.min_h(t.space.medium));
        offset += line.len();
        if index + 1 != lines.len() {
            offset += 1;
        }
    }
    v_flex()
        .w_full()
        .min_w_0()
        .max_w_full()
        .overflow_hidden()
        .p(t.space.small)
        .rounded(t.chat.code_radius)
        .bg(t.code_background)
        .children(rows)
        .into_any_element()
}

/// The open piece in its box, named with its own text.
fn open_piece(
    id: &'static str,
    text_id: impl Into<gpui_kit::ElementId>,
    kind: ArtifactKind,
    language: &str,
    content: &str,
    read_as: &ReadAs,
    cx: &gpui_kit::App,
) -> gpui_kit::AnyElement {
    let t = design::tokens(cx);
    let steps = workflow_sentences(kind, content, read_as);
    let role = if steps.is_some() {
        gpui_kit::Role::List
    } else if kind.previews_as_source() {
        gpui_kit::Role::Code
    } else {
        gpui_kit::Role::Article
    };
    let name = match &steps {
        Some(steps) => {
            let lines: Vec<String> = steps.iter().map(|step| step.text.clone()).collect();
            bounded_reading(&lines.join("\n"))
        }
        None => bounded_reading(content),
    };
    let body = match steps {
        Some(steps) => step_lines(steps, cx),
        None => open_piece_body(text_id, kind, language, content, cx),
    };
    div()
        .id(id)
        .test_support()
        .role(role)
        .aria_label(name)
        .w_full()
        .min_w_0()
        .p(t.space.medium)
        .sovra_surface(Surface::Subtle, cx)
        .sovra_text(TextRole::Reading, cx)
        .child(body)
        .into_any_element()
}

/// A workflow to read: its number and its sentence on a line for each step,
/// further in under the **If** it belongs to.
fn step_lines(steps: Vec<Sentence>, cx: &gpui_kit::App) -> gpui_kit::AnyElement {
    let t = design::tokens(cx);
    v_flex()
        .w_full()
        .min_w_0()
        .gap(t.space.small)
        .children(steps.into_iter().enumerate().map(|(index, step)| {
            h_flex()
                .id(("artifact-workflow-line", index))
                .test_support()
                .role(gpui_kit::Role::ListItem)
                .aria_label(step.text.clone())
                .w_full()
                .min_w_0()
                .items_start()
                .gap(t.space.small)
                .pl(t.workflow.list_inset(step.depth, true))
                .children(step.number.map(|number| {
                    div()
                        .flex_shrink_0()
                        .min_w(t.workflow.list_number)
                        .text_color(t.text_secondary)
                        .child(number)
                }))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .whitespace_normal()
                        .child(design::paragraph(step.text)),
                )
        }))
        .into_any_element()
}

/// The open piece: source kinds are coloured lines, and prose stays prose.
fn open_piece_body(
    id: impl Into<gpui_kit::ElementId>,
    kind: ArtifactKind,
    language: &str,
    content: &str,
    cx: &gpui_kit::App,
) -> gpui_kit::AnyElement {
    if kind == ArtifactKind::Screen {
        reading_text(id, sovra_core::screens::summary_of(content)).into_any_element()
    } else if kind.previews_as_source() {
        coloured_source(language, content, cx)
    } else {
        reading_text(id, content.to_owned()).into_any_element()
    }
}

fn render_card_blurb(
    id: impl Into<gpui_kit::ElementId>,
    blurb: &CardBlurb,
    cx: &Context<ArtifactsView>,
) -> gpui_kit::AnyElement {
    let t = design::tokens(cx);
    let name = blurb_name(blurb);
    match blurb {
        CardBlurb::Sentence(sentence) => div()
            .id(id)
            .test_support()
            .aria_label(name)
            .w_full()
            .min_w_0()
            .overflow_hidden()
            .sovra_text(TextRole::Body, cx)
            .text_color(t.text_secondary)
            .line_clamp(2)
            .child(sentence.clone())
            .into_any_element(),
        CardBlurb::Source { lines, language } => {
            let mono = cx.theme().mono_font_family.clone();
            let mono_size = cx.theme().mono_font_size;
            let ink = cx.theme().foreground;
            let source = lines.join("\n");
            let styles = crate::artifact_highlight::highlight_code(
                language,
                &source,
                cx.theme().highlight_theme.as_ref(),
            );
            let colored = styles.iter().any(|(_, style)| style.color.is_some());
            let mut offset = 0usize;
            let mut rows = Vec::new();
            for (index, line) in lines.iter().enumerate() {
                let row = if colored {
                    source_line_row(line, offset, &styles, &mono, mono_size, ink)
                } else {
                    div()
                        .w_full()
                        .min_w_0()
                        .overflow_hidden()
                        .truncate()
                        .font_family(mono.clone())
                        .text_size(mono_size)
                        .text_color(ink)
                        .child(line.clone())
                };
                rows.push(row);
                offset += line.len();
                if index + 1 != lines.len() {
                    offset += 1;
                }
            }
            v_flex()
                .id(id)
                .test_support()
                .aria_label(name)
                .w_full()
                .min_w_0()
                .max_w_full()
                .overflow_hidden()
                .p(t.space.small)
                .rounded(t.chat.code_radius)
                .bg(t.code_background)
                .children(rows)
                .into_any_element()
        }
    }
}

/// A shared artifact as a card shows it, without its (possibly large) content.
struct SharedCard {
    id: OpHash,
    title: String,
    kind: ArtifactKind,
    shared_by: String,
    shared_at: Timestamp,
    blurb: CardBlurb,
    two_versions: bool,
    /// "Just you and Dad" for a two-person space.
    space_label: Option<String>,
}

/// What the page needs from this computer's group, copied small each render.
struct GroupGlance {
    name: String,
    /// This person may add to the group (not a Viewer).
    can_share: bool,
    /// Everyone else, for "Just Dad".
    others: Vec<(sovra_core::group::PersonId, String)>,
    /// The latest version of each shared artifact.
    cards: Vec<SharedCard>,
}

fn now() -> Timestamp {
    let millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX));
    Timestamp(millis)
}

enum EditExit {
    Library,
    Cancel,
    Artifact(String),
    Shared(OpHash),
}

struct PendingEdit {
    id: String,
    title: String,
    saved_title: String,
    content: String,
}

struct PendingShare {
    local_id: String,
    title: String,
    kind: ArtifactKind,
    language: String,
    content: String,
    author: sovra_core::group::DeviceId,
    space: sovra_core::group::Space,
    before: std::collections::BTreeSet<OpHash>,
    notice: String,
}

pub(crate) struct ArtifactsView {
    shell: WeakEntity<Shell>,
    search: Entity<InputState>,
    filter: ArtifactFilter,
    projects: projects::Browser,
    page: usize,
    folder: Entity<InputState>,
    project_file: Option<String>,
    /// The artifact shown in detail; `None` shows the library.
    open: Option<String>,
    /// The open artifact as last drawn. Buttons share this one copy, and it is
    /// kept while the library's piece is unchanged: a piece carries its text and
    /// every earlier version, far too much to copy per button on every frame.
    open_copy: Option<Rc<Artifact>>,
    editing: bool,
    edit_original: Option<(String, String)>,
    pending_exit: Option<EditExit>,
    pending_save: Option<PendingEdit>,
    save_error: Option<String>,
    scroll: gpui_kit::ScrollHandle,
    confirm_delete: bool,
    title: Entity<InputState>,
    content: Entity<TextareaState>,
    save_dialog: Option<Task<()>>,
    /// The shared group artifact shown in detail, instead of a saved one.
    open_shared: Option<OpHash>,
    /// A shared artifact waiting for "Click again to stop sharing".
    confirm_withdraw: bool,
    /// Why the last "Share with my group" could not go out, in plain words.
    share_error: Option<String>,
    /// Shown after Share or Keep a copy, until another artifact opens.
    share_notice: Option<String>,
    pending_share: Option<PendingShare>,
    pending_keep: Option<ArtifactDraft>,
    pending_withdraw: Option<OpHash>,
    /// Gives up on an answer that never comes, so "Saving…" cannot stay for good.
    answer_wait: Option<Task<()>>,
    /// Which wait is the current one; an older timer that fires does nothing.
    answer_wait_round: u64,
    _search_events: Subscription,
}

/// How long a save, a copy or a share waits for its answer before the page
/// says so and lets the person try again.
const ANSWER_WAIT: std::time::Duration = std::time::Duration::from_secs(30);

impl ArtifactsView {
    pub(crate) fn new(
        shell: WeakEntity<Shell>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let search = cx
            .new(|cx| InputState::new(window, cx).placeholder("Search by name, text or project…"));
        let search_events = cx.subscribe(&search, |view, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                view.page = 0;
                cx.notify();
            }
        });
        Self {
            shell,
            search,
            filter: ArtifactFilter::default(),
            projects: projects::Browser::default(),
            page: 0,
            folder: cx.new(|cx| InputState::new(window, cx).placeholder("Folder name")),
            project_file: None,
            open: None,
            open_copy: None,
            editing: false,
            edit_original: None,
            pending_exit: None,
            pending_save: None,
            save_error: None,
            scroll: gpui_kit::ScrollHandle::new(),
            confirm_delete: false,
            title: cx.new(|cx| InputState::new(window, cx).placeholder("Name")),
            content: cx.new(|cx| TextareaState::new(window, cx).auto_grow(6, 24)),
            save_dialog: None,
            open_shared: None,
            confirm_withdraw: false,
            share_error: None,
            share_notice: None,
            pending_share: None,
            pending_keep: None,
            pending_withdraw: None,
            answer_wait: None,
            answer_wait_round: 0,
            _search_events: search_events,
        }
    }

    /// Opens one artifact (from a chat card or the library).
    pub(crate) fn show(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.editing && self.open.as_deref() == Some(id) {
            return;
        }
        if self.confirm_edit_exit(EditExit::Artifact(id.to_owned()), cx) {
            return;
        }
        self.project_file = None;
        self.projects.clear_link();
        self.open = Some(id.to_owned());
        self.open_shared = None;
        self.editing = false;
        self.confirm_delete = false;
        self.share_error = None;
        self.share_notice = None;
        self.scroll_to_start();
        cx.notify();
    }

    fn show_shared(&mut self, id: OpHash, cx: &mut Context<Self>) {
        if self.confirm_edit_exit(EditExit::Shared(id), cx) {
            return;
        }
        self.open = None;
        self.open_shared = Some(id);
        // A copy still being saved belongs to the piece that was open.
        self.pending_keep = None;
        self.editing = false;
        self.confirm_withdraw = false;
        self.share_error = None;
        self.share_notice = None;
        self.scroll_to_start();
        cx.notify();
    }

    /// Opening or leaving a piece starts at the top, so the name is not left
    /// under a scroll position from the library.
    fn scroll_to_start(&self) {
        self.scroll.set_offset(gpui_kit::Point::default());
    }

    fn back_to_library(&mut self, cx: &mut Context<Self>) {
        if self.confirm_edit_exit(EditExit::Library, cx) {
            return;
        }
        self.open = None;
        self.open_shared = None;
        self.editing = false;
        self.share_error = None;
        self.share_notice = None;
        self.scroll_to_start();
        cx.notify();
    }

    fn confirm_edit_exit(&mut self, destination: EditExit, cx: &mut Context<Self>) -> bool {
        if self.pending_save.is_some() {
            return true;
        }
        let changed = self.editing
            && self.edit_original.as_ref().is_some_and(|(title, content)| {
                self.title.read(cx).value().as_str() != title
                    || self.content.read(cx).value().as_str() != content
            });
        if changed {
            self.pending_exit = Some(destination);
            self.scroll.set_offset(gpui_kit::Point::default());
            cx.notify();
        } else {
            self.pending_exit = None;
        }
        changed
    }

    fn discard_edit(&mut self, cx: &mut Context<Self>) {
        self.editing = false;
        self.edit_original = None;
        match self.pending_exit.take() {
            Some(EditExit::Library) => self.back_to_library(cx),
            Some(EditExit::Artifact(id)) => self.show(&id, cx),
            Some(EditExit::Shared(id)) => self.show_shared(id, cx),
            Some(EditExit::Cancel) | None => {}
        }
        cx.notify();
    }

    /// The group this computer is in, if any, with its latest shared artifacts.
    fn group_glance(&self, cx: &Context<Self>) -> Option<GroupGlance> {
        self.glance(true, cx)
    }

    /// The group's name and people only, for pages that show no shared cards.
    fn group_summary(&self, cx: &Context<Self>) -> Option<GroupGlance> {
        self.glance(false, cx)
    }

    fn glance(&self, with_cards: bool, cx: &Context<Self>) -> Option<GroupGlance> {
        let shell = self.shell.upgrade()?;
        let read_as = ReadAs::of(shell.read(cx));
        let groups = shell.read(cx).groups(cx);
        let group = groups.group.as_ref()?;
        let cards = groups
            .artifacts
            .iter()
            .filter(|artifact| with_cards && artifact.is_latest())
            .map(|artifact| SharedCard {
                id: artifact.id,
                title: artifact.title.clone(),
                kind: artifact.kind,
                shared_by: artifact.shared_by.clone(),
                shared_at: artifact.shared_at,
                blurb: card_blurb(
                    artifact.kind,
                    &artifact.language,
                    &artifact.content,
                    &read_as,
                    || snippet(&artifact.content),
                ),
                two_versions: matches!(artifact.status, DetailStatus::Disputed { .. }),
                space_label: groups.space_label(&artifact.space),
            })
            .collect();
        Some(GroupGlance {
            name: group.name.clone(),
            can_share: groups
                .my_role()
                .is_some_and(sovra_core::group::Role::writes),
            others: groups.others(),
            cards,
        })
    }

    /// How a saved artifact stands with the group (`None` outside a group).
    fn sharing(&self, artifact: &Artifact, cx: &Context<Self>) -> Option<SharingState> {
        let shell = self.shell.upgrade()?;
        let groups = shell.read(cx).groups(cx);
        groups.group.as_ref()?;
        let me = groups.this_computer?;
        Some(sharing_state(
            &artifact.id,
            &artifact.source.shared_from,
            &artifact.title,
            &artifact.content,
            &me,
            &groups.artifacts,
        ))
    }

    /// One shared artifact, and whether this computer's person may stop sharing it.
    fn shared(&self, id: &OpHash, cx: &Context<Self>) -> Option<(SharedArtifact, bool)> {
        let shell = self.shell.upgrade()?;
        let groups = shell.read(cx).groups(cx);
        let artifact = groups
            .artifacts
            .iter()
            .find(|artifact| artifact.id == *id)?;
        let me = groups.this_computer?;
        let my_person = groups
            .group
            .as_ref()
            .and_then(|group| group.owner_of(&me))
            .map(|member| member.person);
        let mine = my_person.is_some() && artifact.person == my_person;
        Some((artifact.clone(), mine || groups.can_manage()))
    }

    /// A saved copy of any version of the shared artifact `id`, if this computer has one.
    fn my_copy_of(&self, id: OpHash, cx: &Context<Self>) -> Option<String> {
        let shell = self.shell.upgrade()?;
        let shell = shell.read(cx);
        let versions: Vec<String> = lineage_ids(id, &shell.groups(cx).artifacts)
            .iter()
            .map(OpHash::to_hex)
            .collect();

        shell
            .workspace()
            .artifacts
            .artifacts
            .iter()
            .find(|artifact| versions.contains(&artifact.source.shared_from))
            .map(|artifact| artifact.id.clone())
    }

    fn share_with_group(
        &mut self,
        artifact: &Artifact,
        version_of: Option<OpHash>,
        with: Option<&(sovra_core::group::PersonId, String)>,
        group: &str,
        cx: &mut Context<Self>,
    ) {
        if self.pending_share.is_some() || self.pending_withdraw.is_some() {
            return;
        }
        if let Err(error) = check_artifact(&artifact.title, &artifact.language, &artifact.content) {
            self.share_error = Some(format!("This can't be shared: {error}."));
            self.share_notice = None;
            cx.notify();
            return;
        }
        let Some(shell) = self.shell.upgrade() else {
            return;
        };
        let groups = shell.read(cx).groups(cx);
        let Some(author) = groups.this_computer else {
            return;
        };
        let space = if let Some(original) = version_of {
            groups
                .artifacts
                .iter()
                .find(|item| item.id == original)
                .map_or(sovra_core::group::Space::Group, |item| item.space)
        } else {
            match with {
                Some((person, _)) => {
                    let Some(me) = groups.my_person() else {
                        return;
                    };
                    sovra_core::group::Space::pair(me, *person)
                }
                None => sovra_core::group::Space::Group,
            }
        };
        let before = groups.artifacts.iter().map(|item| item.id).collect();
        let sent =
            cx.global::<RuntimeClient>()
                .0
                .send(Command::Group(GroupCommand::ShareArtifact {
                    title: artifact.title.clone(),
                    kind: artifact.kind,
                    language: artifact.language.clone(),
                    content: artifact.content.clone(),
                    new_version_of: version_of,
                    local_id: artifact.id.clone(),
                    with: with.map(|(person, _)| *person),
                }));
        self.share_notice = None;
        if sent.is_ok() {
            self.share_error = None;
            let notice = if version_of.is_some() {
                "Shared changes with the original audience. Their computers receive this version when they connect.".into()
            } else {
                match with {
                    Some((_, name)) => format!(
                        "Shared with just {name}. Their computers receive it when they connect."
                    ),
                    None => {
                        format!(
                            "Shared with {group}. Other computers receive it when they connect."
                        )
                    }
                }
            };
            self.pending_share = Some(PendingShare {
                local_id: artifact.id.clone(),
                title: artifact.title.trim().to_owned(),
                kind: artifact.kind,
                language: artifact.language.trim().to_owned(),
                content: artifact.content.clone(),
                author,
                space,
                before,
                notice,
            });
            self.wait_for_answer(cx);
        } else {
            self.share_error =
                Some("Sharing couldn't start. Your saved artifact is safe. Try again.".into());
        }
        cx.notify();
    }

    fn keep_copy(&mut self, artifact: &SharedArtifact, cx: &mut Context<Self>) {
        if self.pending_keep.is_some() {
            return;
        }
        let draft = ArtifactDraft {
            title: artifact.title.clone(),
            kind: artifact.kind,
            language: artifact.language.clone(),
            content: artifact.content.to_string(),
            source: ArtifactSource {
                session_id: String::new(),
                message_id: String::new(),
                author: artifact.shared_by.clone(),
                shared_from: artifact.id.to_hex(),
            },
        };
        let sent = cx
            .global::<RuntimeClient>()
            .0
            .send(Command::Artifacts(ArtifactCommand::Save(draft.clone())));
        self.share_notice = None;
        if sent.is_ok() {
            self.pending_keep = Some(draft);
            self.share_error = None;
            self.wait_for_answer(cx);
        } else {
            self.share_error = Some(
                "Couldn't start saving a copy. The shared artifact is still here. Try again."
                    .into(),
            );
        }
        cx.notify();
    }

    pub(crate) fn group_event(
        &mut self,
        event: &sovra_core::group::GroupEvent,
        cx: &mut Context<Self>,
    ) {
        use sovra_core::group::GroupEvent;
        if let GroupEvent::Artifacts(items) = event {
            if let Some(pending) = &self.pending_share
                && items.iter().any(|item| {
                    item.author == pending.author
                        && item.origin == pending.local_id
                        && item.space == pending.space
                        && item.title == pending.title
                        && item.kind == pending.kind
                        && item.language == pending.language
                        && *item.content == *pending.content
                        && !pending.before.contains(&item.id)
                })
            {
                if self.open.as_ref() == Some(&pending.local_id) {
                    self.share_notice = Some(pending.notice.clone());
                    self.share_error = None;
                }
                self.pending_share = None;
            }
            if let Some(id) = self.pending_withdraw
                && items.iter().any(|item| {
                    item.id == id
                        && matches!(
                            item.status,
                            DetailStatus::Withdrawn | DetailStatus::Redacted
                        )
                })
            {
                if self.open_shared == Some(id) {
                    self.share_notice =
                        Some("Stopped sharing. Copies people kept stay theirs.".into());
                    self.share_error = None;
                }
                self.pending_withdraw = None;
            }
        }
        if let GroupEvent::Problem(problem) = event
            && (self.pending_share.is_some() || self.pending_withdraw.is_some())
        {
            self.pending_share = None;
            self.pending_withdraw = None;
            self.share_notice = None;
            self.share_error = Some(format!(
                "Could not confirm the change. Your saved artifact is safe. Try again. {}",
                problem.message()
            ));
        }
        if matches!(event, GroupEvent::LeftGroup) {
            self.pending_share = None;
            self.pending_withdraw = None;
            self.share_notice = None;
        }
        cx.notify();
    }

    /// Reads the shell's library in place. Copying all of it (every artifact's
    /// contents) on each redraw cost more than the drawing; callers copy only
    /// what they show.
    fn with_library<T>(
        &self,
        cx: &Context<Self>,
        read: impl FnOnce(&sovra_core::artifacts::ArtifactLibrary) -> T,
    ) -> Option<T> {
        let shell = self.shell.upgrade()?;
        Some(read(&shell.read(cx).workspace().artifacts))
    }

    /// What a workflow's sentences are written with.
    fn read_as(&self, cx: &Context<Self>) -> ReadAs {
        self.shell.upgrade().map_or_else(
            || ReadAs {
                apps: Rc::default(),
                zone: LocalZone::utc(),
            },
            |shell| ReadAs::of(shell.read(cx)),
        )
    }

    fn build_status(&self, id: &str, cx: &Context<Self>) -> Option<String> {
        self.with_library(cx, |library| library.builds.get(id).cloned())
            .flatten()
    }

    fn deployment(&self, id: &str, cx: &Context<Self>) -> Option<String> {
        self.with_library(cx, |library| library.deployments.get(id).cloned())
            .flatten()
    }

    fn send(command: ArtifactCommand, cx: &mut Context<Self>) {
        let _ = cx
            .global::<RuntimeClient>()
            .0
            .send(Command::Artifacts(command));
    }

    fn start_edit(&mut self, artifact: &Artifact, window: &mut Window, cx: &mut Context<Self>) {
        self.save_error = None;
        self.edit_original = Some((artifact.title.clone(), artifact.content.clone()));
        self.pending_exit = None;
        self.confirm_delete = false;
        let title = artifact.title.clone();
        let content = artifact.content.clone();
        self.title
            .update(cx, |input, cx| input.set_value(title, window, cx));
        self.content
            .update(cx, |input, cx| input.set_value(content, window, cx));
        self.editing = true;
        cx.notify();
    }

    fn save_edit(&mut self, artifact: &Artifact, cx: &mut Context<Self>) {
        if self.pending_save.is_some() {
            return;
        }
        let title = self.title.read(cx).value().to_string();
        let content = self.content.read(cx).value().to_string();
        let mut expected = artifact.clone();
        expected.edit(&title, &content, artifact.updated_at);
        let sent = cx
            .global::<RuntimeClient>()
            .0
            .send(Command::Artifacts(ArtifactCommand::Edit {
                id: artifact.id.clone(),
                title: title.clone(),
                content: content.clone(),
            }));
        self.pending_exit = None;
        if sent.is_ok() {
            self.save_error = None;
            self.pending_save = Some(PendingEdit {
                id: artifact.id.clone(),
                title,
                saved_title: expected.title,
                content,
            });
            self.wait_for_answer(cx);
        } else {
            self.save_error =
                Some("Sovra could not start saving. Your changes are still here.".into());
        }
        cx.notify();
    }

    /// Starts (or restarts) the bounded wait for the answer to what was just
    /// sent. Answers carry no id, and one that is lost would otherwise leave
    /// "Saving…" and its disabled buttons until the app is restarted.
    fn wait_for_answer(&mut self, cx: &mut Context<Self>) {
        self.answer_wait_round += 1;
        let round = self.answer_wait_round;
        self.answer_wait = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(ANSWER_WAIT).await;
            let _ = this.update(cx, |view, cx| view.answer_wait_ran_out(round, cx));
        }));
    }

    fn answer_wait_ran_out(&mut self, round: u64, cx: &mut Context<Self>) {
        if round != self.answer_wait_round {
            return;
        }
        self.answer_wait = None;
        if self.pending_save.take().is_some() {
            self.save_error = Some(
                "Sovra has not confirmed the save yet. Your changes are still here. Try saving again."
                    .into(),
            );
        }
        if self.pending_keep.take().is_some() {
            self.share_notice = None;
            self.share_error = Some(
                "Sovra has not confirmed the copy yet. The shared artifact is still here. Try again."
                    .into(),
            );
        }
        if self.pending_share.take().is_some() | self.pending_withdraw.take().is_some() {
            self.share_notice = None;
            self.share_error = Some(
                "Your group has not answered yet. Your saved artifact is safe. Try again.".into(),
            );
        }
        self.project_link_timed_out();
        cx.notify();
    }

    pub(crate) fn artifact_event(&mut self, event: &ArtifactEvent, cx: &mut Context<Self>) {
        if let Some(pending) = &self.pending_keep {
            if let ArtifactEvent::Saved(saved) = event
                // The runtime tidies and shortens the title before saving, so the
                // copy is recognised by what it is a copy of, not by its name.
                && saved.source.shared_from == pending.source.shared_from
                && saved.kind == pending.kind
                && saved.content == pending.content
            {
                if self
                    .open_shared
                    .is_some_and(|id| id.to_hex() == pending.source.shared_from)
                {
                    self.share_notice =
                        Some("Kept a copy in your artifacts. Open your copy to edit it.".into());
                    self.share_error = None;
                }
                self.pending_keep = None;
                cx.notify();
            } else if let ArtifactEvent::Error(message) = event {
                self.pending_keep = None;
                self.share_notice = None;
                self.share_error = Some(format!(
                    "Couldn't save a copy. The shared artifact is still here. Try again. {message}"
                ));
                cx.notify();
            }
        }
        let Some(pending) = self.pending_save.as_ref() else {
            // An unrelated error may have cleared the pending record before the
            // real answer came: the saved text is still the new baseline, so the
            // form does not ask about "unsaved changes" that were in fact saved.
            if self.editing
                && let ArtifactEvent::Saved(saved) = event
                && self.open.as_deref() == Some(saved.id.as_str())
            {
                self.edit_original = Some((saved.title.clone(), saved.content.clone()));
                self.save_error = None;
                cx.notify();
            }
            return;
        };
        match event {
            ArtifactEvent::Saved(saved)
                if saved.id == pending.id
                    && saved.title == pending.saved_title
                    && saved.content == pending.content =>
            {
                // Typing can continue during IO; a completed save must never hide newer edits.
                let unchanged = self.title.read(cx).value().as_str() == pending.title
                    && self.content.read(cx).value().as_str() == pending.content;
                self.edit_original = Some((saved.title.clone(), saved.content.clone()));
                self.pending_save = None;
                self.save_error = None;
                if unchanged {
                    self.editing = false;
                }
                cx.notify();
            }
            ArtifactEvent::Error(message) => {
                self.pending_save = None;
                self.save_error = Some(format!(
                    "Could not confirm the save. Your changes are still here. Try saving again. {message}"
                ));
                cx.notify();
            }
            ArtifactEvent::Loaded(_)
            | ArtifactEvent::Saved(_)
            | ArtifactEvent::BuildStatus { .. }
            | ArtifactEvent::Deployed { .. }
            | ArtifactEvent::DeploymentStopped { .. }
            | ArtifactEvent::Deleted { .. }
            | ArtifactEvent::Exported { .. } => {}
        }
    }

    fn save_copy(&mut self, artifact: &Artifact, cx: &mut Context<Self>) {
        if crate::remote_control_view::is_remote_input(cx) {
            if let Some(shell) = self.shell.upgrade() {
                shell.update(cx, |shell, cx| {
                    shell.state.artifacts.notice =
                        Some("Save a copy directly on this computer.".into());
                    shell.refresh(cx);
                });
            }
            return;
        }
        let id = artifact.id.clone();
        let home = std::env::home_dir().unwrap_or_default();
        let downloads = home.join("Downloads");
        let directory = if downloads.is_dir() { downloads } else { home };
        let chosen = cx.prompt_for_new_path(&directory, Some(&artifact.file_name()));
        self.save_dialog = Some(cx.spawn(async move |_, cx| {
            if let Ok(Ok(Some(path))) = chosen.await {
                cx.update(|cx| {
                    let _ = cx.global::<RuntimeClient>().0.send(Command::Artifacts(
                        ArtifactCommand::Export {
                            id,
                            path: path.to_string_lossy().into_owned(),
                        },
                    ));
                });
            }
        }));
    }
}

impl Render for ArtifactsView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = design::tokens(cx);
        let (open, notice) = self
            .with_library(cx, |library| {
                let open =
                    self.open
                        .as_ref()
                        .and_then(|id| library.get(id))
                        .map(|live| match &self.open_copy {
                            Some(copy) if **copy == *live => copy.clone(),
                            _ => Rc::new(live.clone()),
                        });
                (open, library.notice.clone())
            })
            .unwrap_or_default();
        self.open_copy.clone_from(&open);
        let shared = self
            .open_shared
            .and_then(|id| self.shared(&id, cx))
            .map(|(artifact, may_withdraw)| (Rc::new(artifact), may_withdraw));
        let body = match (open, shared) {
            (Some(artifact), _) => self.detail(&artifact, cx).into_any_element(),
            (None, Some((artifact, may_withdraw))) => self
                .shared_detail(&artifact, may_withdraw, cx)
                .into_any_element(),
            (None, None) => {
                let data = self.list_data(cx);
                self.list(data, cx).into_any_element()
            }
        };
        v_flex()
            .id("sovra-artifacts-view")
            .test_support()
            .role(gpui_kit::Role::ScrollView)
            .aria_label("Artifacts")
            .size_full()
            .min_w_0()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .p(t.space.medium)
            .child(
                v_flex()
                    .w_full()
                    .max_w(t.layout.page_width)
                    .mx_auto()
                    .gap(t.space.large)
                    .children(notice.map(|notice| {
                        div()
                            .id("artifacts-notice")
                            .test_support()
                            .role(gpui_kit::Role::Note)
                            .aria_label(notice.clone())
                            .sovra_text(TextRole::Caption, cx)
                            .text_color(t.text_secondary)
                            .child(notice)
                    }))
                    .child(body),
            )
    }
}

/// Cards on one page of the library.
const PAGE_SIZE: usize = 24;

/// What the library list shows, copied out of the shell in one read.
#[derive(Default)]
struct ListData {
    /// The artifacts on the current page only.
    shown: Vec<gpui_kit::AnyElement>,
    project_names: Vec<(String, String)>,
    sections: std::collections::BTreeMap<Section, usize>,
    recording_problem: Option<String>,
    with_projects: bool,
    /// How many match the search and filters, across every page.
    matching: usize,
    /// The current page, already kept inside the pages that exist.
    page: usize,
    collections: std::collections::BTreeMap<String, usize>,
    kind_counts: Vec<(ArtifactKind, usize)>,
    total: usize,
}

impl ArtifactsView {
    fn list_data(&self, cx: &Context<Self>) -> ListData {
        let filter = ArtifactFilter {
            kind: self.filter.kind,
            collection: self.filter.collection.clone(),
            favorites_only: self.filter.favorites_only,
            sort: self.filter.sort,
            query: self.search.read(cx).value().to_string(),
        };
        let Some(shell) = self.shell.upgrade() else {
            return ListData::default();
        };
        let state = shell.read(cx).workspace();
        let library = &state.artifacts;
        let projects = &state.projects;
        let project_names: Vec<_> = projects
            .book
            .active()
            .into_iter()
            .map(|p| (p.id.clone(), p.name.clone()))
            .collect();
        let read_as = ReadAs::of(shell.read(cx));
        let results = library.browse(
            projects,
            self.projects.scope.as_deref(),
            self.projects.section,
            &filter,
            &read_as.zone,
        );
        let matching = results.items.len();
        let page = self.page.min(matching.div_ceil(PAGE_SIZE).max(1) - 1);
        let now = now();
        let (collections, kind_counts) = if let Some(scope_id) = self.projects.scope.as_deref() {
            let scoped = projects.book.get(scope_id);
            let mut cols = std::collections::BTreeMap::new();
            let mut kinds = std::collections::BTreeMap::new();
            for artifact in &library.artifacts {
                if scoped.is_some_and(|p| p.includes_artifact(artifact)) {
                    *cols.entry(artifact.collection.clone()).or_default() += 1;
                    *kinds.entry(artifact.kind).or_default() += 1;
                }
            }
            let kind_counts = KINDS
                .iter()
                .filter_map(|info| {
                    kinds
                        .get(&info.kind)
                        .copied()
                        .filter(|c| *c > 0)
                        .map(|c| (info.kind, c))
                })
                .collect();
            (cols, kind_counts)
        } else {
            (library.collections(), library.kind_counts())
        };
        ListData {
            shown: results
                .items
                .into_iter()
                .enumerate()
                .skip(page * PAGE_SIZE)
                .take(PAGE_SIZE)
                .map(|(index, entry)| projects::card(entry, index, now, &read_as, cx))
                .collect(),
            matching,
            page,
            collections,
            kind_counts,
            total: results.total,
            sections: results.counts,
            recording_problem: projects.recording_notice.clone(),
            with_projects: !project_names.is_empty()
                || self.projects.scope.is_some()
                || self.projects.section.is_some(),
            project_names,
        }
    }

    fn list(&self, data: ListData, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = design::tokens(cx);
        let ListData {
            shown,
            matching,
            page,
            collections,
            kind_counts,
            project_names,
            sections,
            with_projects,
            recording_problem,
            total,
        } = data;
        let page_count = matching.div_ceil(PAGE_SIZE).max(1);
        let mut filters = h_flex()
            .id("artifact-folders")
            .test_support()
            .w_full()
            .min_w_0()
            .flex_wrap()
            .items_center()
            .gap(t.space.compact)
            .child(
                library_control("artifact-folder-all", "All folders", cx)
                    .selected(self.filter.collection.is_none())
                    .toggled(self.filter.collection.is_none())
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.filter.collection = None;
                        view.page = 0;
                        cx.notify();
                    })),
            )
            .child(
                library_control("artifact-favorites", "Favorites", cx)
                    .selected(self.filter.favorites_only)
                    .toggled(self.filter.favorites_only)
                    .on_click(cx.listener(move |view, _, _, cx| {
                        let enabling = !view.filter.favorites_only;
                        if enabling {
                            view.projects.section = with_projects.then_some(Section::Saved);
                        }
                        view.filter.favorites_only = enabling;
                        view.page = 0;
                        cx.notify();
                    })),
            );
        for (index, (folder, count)) in collections.into_iter().enumerate() {
            let label = if folder.is_empty() {
                "Unfiled"
            } else {
                &folder
            };
            let picked = self.filter.collection.as_ref() == Some(&folder);
            filters = filters.child(
                library_control(("artifact-folder", index), format!("{label} ({count})"), cx)
                    .selected(picked)
                    .toggled(picked)
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.projects.section = with_projects.then_some(Section::Saved);
                        view.filter.collection = Some(folder.clone());
                        view.page = 0;
                        cx.notify();
                    })),
            );
        }
        for (index, (sort, label)) in [
            (ArtifactSort::Recent, "Recently updated"),
            (ArtifactSort::Name, "Name A–Z"),
            (ArtifactSort::Oldest, "Oldest first"),
        ]
        .into_iter()
        .enumerate()
        {
            let picked = self.filter.sort == sort;
            filters = filters.child(
                library_control(("artifact-sort", index), label, cx)
                    .selected(picked)
                    .toggled(picked)
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.filter.sort = sort;
                        view.page = 0;
                        cx.notify();
                    })),
            );
        }
        let paging = h_flex()
            .w_full()
            .min_w_0()
            .flex_wrap()
            .items_center()
            .gap(t.space.small)
            .child(
                design::button("artifact-page-previous", "Previous", cx)
                    .disabled(page == 0)
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.page = page.saturating_sub(1);
                        cx.notify();
                    })),
            )
            .child(
                div()
                    .min_w_0()
                    .whitespace_normal()
                    .child(design::paragraph(format!(
                        "Page {} of {page_count} · {} results",
                        page + 1,
                        matching
                    ))),
            )
            .child(
                design::button("artifact-page-next", "Next", cx)
                    .disabled(page + 1 >= page_count)
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.page = page + 1;
                        cx.notify();
                    })),
            );
        let now = now();
        let kinds_label = if with_projects {
            "All types".to_owned()
        } else {
            format!("All ({total})")
        };
        filters = filters.child(
            library_control("artifact-kind-all", kinds_label, cx)
                .selected(self.filter.kind.is_none())
                .toggled(self.filter.kind.is_none())
                .on_click(cx.listener(|view, _, _, cx| {
                    view.filter.kind = None;
                    view.page = 0;
                    cx.notify();
                })),
        );
        for (kind, count) in kind_counts {
            let index = KINDS
                .iter()
                .position(|info| info.kind == kind)
                .unwrap_or_default();
            let picked = self.filter.kind == Some(kind);
            filters = filters.child(
                library_control(
                    ("artifact-kind", index),
                    format!("{} ({count})", kind.info().plural),
                    cx,
                )
                .icon(Icon::new(kind_icon(kind)))
                .selected(picked)
                .toggled(picked)
                .on_click(cx.listener(move |view, _, _, cx| {
                    view.projects.section = with_projects.then_some(Section::Saved);
                    view.filter.kind = Some(kind);
                    view.page = 0;
                    cx.notify();
                })),
            );
        }
        let show_shared = self.projects.scope.is_none()
            && self.projects.section.is_none()
            && self.search.read(cx).value().trim().is_empty();
        let shared_section = show_shared
            .then(|| self.group_glance(cx))
            .flatten()
            .filter(|glance| !glance.cards.is_empty())
            .map(|glance| shared_section(&glance, now, cx));
        let content = if total == 0 {
            empty_state(cx).into_any_element()
        } else if shown.is_empty() {
            v_flex()
                .id("artifacts-no-results")
                .test_support()
                .w_full()
                .min_w_0()
                .gap(t.space.small)
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .whitespace_normal()
                        .sovra_text(TextRole::Body, cx)
                        .text_color(t.text_secondary)
                        .child(design::paragraph(if with_projects {
                            "No items match this search and these filters."
                        } else {
                            "No saved work matches this search and these filters."
                        })),
                )
                .child(
                    h_flex().w_full().min_w_0().flex_wrap().child(
                        design::button(
                            "artifact-clear-filters",
                            if with_projects {
                                "Show all"
                            } else {
                                "Show all saved work"
                            },
                            cx,
                        )
                        .on_click(cx.listener(|view, _, window, cx| {
                            view.projects.reset_scope();
                            view.filter.kind = None;
                            view.filter.collection = None;
                            view.filter.favorites_only = false;
                            view.search
                                .update(cx, |input, cx| input.set_value("", window, cx));
                            view.page = 0;
                            cx.notify();
                        })),
                    ),
                )
                .into_any_element()
        } else {
            h_flex()
                .id("artifact-grid")
                .test_support()
                .w_full()
                .flex_wrap()
                .gap(t.space.medium)
                .items_start()
                .children(shown)
                .into_any_element()
        };
        let tools = (total > 0).then(|| {
            v_flex()
                .id("artifact-library-tools")
                .test_support()
                .w_full()
                .min_w_0()
                .gap(t.space.small)
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .max_w(t.layout.reading_width)
                        .child(Input::new(&self.search).id("artifact-search").aria_label(
                            if with_projects {
                                "Search by name, text or project"
                            } else {
                                "Search your saved work"
                            },
                        )),
                )
                .when(with_projects, |tools| {
                    tools.child(self.library_navigation(&project_names, &sections, cx))
                })
                .when(!with_projects || self.projects.filters, |tools| {
                    tools.child(filters)
                })
        });
        v_flex()
            .w_full()
            .min_w_0()
            .gap(t.space.small)
            .child(library_header(cx))
            .children(tools)
            .children(recording_problem.map(|message| Self::recording_error(message, cx)))
            .when(show_shared, |page| page.children(shared_section))
            .children((page_count > 1).then_some(paging))
            .child(content)
    }

    fn detail(&self, artifact: &Rc<Artifact>, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = design::tokens(cx);
        let info = artifact.kind.info();
        let made_by = if artifact.source.author.is_empty() {
            "You".to_owned()
        } else {
            artifact.source.author.clone()
        };
        let when = format_relative_time(artifact.updated_at, now());
        // Pointer copies: every button below shares the one piece.
        let copied = artifact.clone();
        let opened = artifact.clone();
        let exported = artifact.clone();
        let edited = artifact.clone();
        let id = artifact.id.clone();
        let group = self.group_summary(cx).filter(|glance| glance.can_share);
        let sharing = group.as_ref().and_then(|_| self.sharing(artifact, cx));
        let mut actions = h_flex()
            .id("artifact-actions")
            .w_full()
            .min_w_0()
            .flex_wrap()
            .gap(t.space.small)
            .child(
                design::button("artifact-copy", "Copy", cx)
                    .icon(Icon::new(IconName::Copy))
                    .on_click(move |_, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(copied.content.clone()));
                    }),
            )
            .child(
                design::button("artifact-save-copy", "Save to my computer", cx)
                    .icon(Icon::new(IconName::Download))
                    .on_click(cx.listener(move |view, _, _, cx| view.save_copy(&exported, cx))),
            );
        if info.opens_in_browser && artifact.kind != ArtifactKind::Project {
            actions = actions.child(
                design::primary_button("artifact-open-browser", "Open in browser", cx)
                    .icon(Icon::new(IconName::ExternalLink))
                    .on_click(cx.listener(move |_, _, _, cx| {
                        Self::send(
                            ArtifactCommand::Open {
                                id: opened.id.clone(),
                            },
                            cx,
                        );
                    })),
            );
        }
        if artifact.kind == ArtifactKind::Screen {
            let screen_id = artifact.id.clone();
            actions = actions.child(
                design::primary_button("artifact-open-screen", "Open", cx)
                    .icon(Icon::new(IconName::AppWindow))
                    .on_click(cx.listener(move |view, _, _, cx| {
                        if let Some(shell) = view.shell.upgrade() {
                            shell.update(cx, |shell, cx| shell.open_screen(&screen_id, cx));
                        }
                    })),
            );
        }
        if artifact.kind == ArtifactKind::Project {
            let project_id = artifact.id.clone();
            actions = actions.child(
                design::primary_button("artifact-build-project", "Build and open", cx)
                    .disabled(self.build_status(&artifact.id, cx).is_some())
                    .on_click(cx.listener(move |view, _, _, cx| {
                        if let Some(shell) = view.shell.upgrade() {
                            let session_id = shell.read(cx).state.session_id.clone();
                            Self::send(
                                ArtifactCommand::RunProject {
                                    id: project_id.clone(),
                                    session_id,
                                },
                                cx,
                            );
                            shell.update(cx, |shell, cx| {
                                shell.select_tab(sovra_core::NavTab::Chat, cx);
                            });
                        }
                    })),
            );
        }
        if artifact.kind == ArtifactKind::Webpage {
            let deploy_id = artifact.id.clone();
            actions = actions.child(
                design::button("artifact-deploy", "Run website", cx).on_click(cx.listener(
                    move |_, _, _, cx| {
                        Self::send(
                            ArtifactCommand::Deploy {
                                id: deploy_id.clone(),
                            },
                            cx,
                        );
                    },
                )),
            );
        }
        if info.opens_in_browser
            && let Some(url) = self.deployment(&artifact.id, cx)
        {
            let stop_id = artifact.id.clone();
            actions = actions
                .child(
                    design::button("artifact-website-open", "View website", cx)
                        .on_click(move |_, _, cx| cx.open_url(&url)),
                )
                .child(
                    design::button("artifact-website-stop", "Stop website", cx).on_click(
                        cx.listener(move |_, _, _, cx| {
                            Self::send(
                                ArtifactCommand::StopDeployment {
                                    id: stop_id.clone(),
                                },
                                cx,
                            );
                        }),
                    ),
                );
        }
        let mut share_status = None;
        if let (Some(group), Some(sharing)) = (group, sharing) {
            let label = match &sharing {
                SharingState::NotShared => Some(format!("Share with {}", group.name)),
                SharingState::Changed { .. } => Some("Share your changes".to_owned()),
                SharingState::UpToDate => {
                    share_status = Some("This version is shared. Recipients receive it when their computers connect.".into());
                    None
                }
            };
            if let Some(label) = label {
                let version_of = match sharing {
                    SharingState::Changed { version_of } => Some(version_of),
                    SharingState::NotShared | SharingState::UpToDate => None,
                };
                let shared = artifact.clone();
                let name = group.name.clone();
                actions = actions.child(
                    design::button("artifact-share-group", label, cx)
                        .disabled(self.pending_share.is_some() || self.pending_withdraw.is_some())
                        .icon(Icon::new(IconName::Users))
                        .on_click(cx.listener(move |view, _, _, cx| {
                            view.share_with_group(&shared, version_of, None, &name, cx);
                        })),
                );
                // A brand-new share may go to just one person instead.
                if version_of.is_none() {
                    for (index, other) in group.others.iter().take(4).enumerate() {
                        let shared = artifact.clone();
                        let name = group.name.clone();
                        let other = other.clone();
                        actions = actions.child(
                            design::button(
                                ("artifact-share-just", index),
                                format!("Just {}", other.1),
                                cx,
                            )
                            .ghost()
                            .accessibility_label(format!("Share only with {}", other.1))
                            .disabled(
                                self.pending_share.is_some() || self.pending_withdraw.is_some(),
                            )
                            .on_click(cx.listener(
                                move |view, _, _, cx| {
                                    view.share_with_group(&shared, None, Some(&other), &name, cx);
                                },
                            )),
                        );
                    }
                }
            }
        }
        // A screen is changed by saying what to change, beside the screen itself.
        // A workflow is changed on its own page, where every change is checked.
        if !self.editing && !matches!(artifact.kind, ArtifactKind::Screen | ArtifactKind::Workflow)
        {
            actions = actions.child(
                design::button("artifact-edit", "Edit", cx)
                    .icon(Icon::new(IconName::Pencil))
                    .on_click(cx.listener(move |view, _, window, cx| {
                        view.start_edit(&edited, window, cx);
                    })),
            );
        }
        // A workflow is deleted for good, with everything kept of it, so its
        // yes stands apart, as on its own page. Other things only leave this list.
        let asks_apart = self.confirm_delete && artifact.kind == ArtifactKind::Workflow;
        let deletes = cx.listener(move |view: &mut Self, _: &ClickEvent, _, cx| {
            if view.confirm_delete {
                Self::send(ArtifactCommand::Delete { id: id.clone() }, cx);
                view.open = None;
                view.confirm_delete = false;
            } else {
                view.confirm_delete = true;
            }
            cx.notify();
        });
        actions = if asks_apart {
            actions.children(crate::workflow_panel::parts::keep_or_delete(
                "artifact-delete",
                "artifact-delete-yes",
                None,
                cx.listener(|view, _, _, cx| {
                    view.confirm_delete = false;
                    cx.notify();
                }),
                deletes,
                cx,
            ))
        } else {
            actions.child(
                design::button(
                    "artifact-delete",
                    if self.confirm_delete {
                        "Click again to delete"
                    } else {
                        "Delete"
                    },
                    cx,
                )
                .ghost()
                .on_click(deletes),
            )
        };
        let organize = artifact.clone();
        let favorite = artifact.clone();
        let train_id = artifact.id.clone();
        let folder_name = if artifact.collection.is_empty() {
            "Unfiled"
        } else {
            &artifact.collection
        };
        let organization = v_flex()
            .w_full()
            .min_w_0()
            .gap(t.space.small)
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .whitespace_normal()
                    .child(design::paragraph(format!("Folder: {folder_name}"))),
            )
            // Only written work can teach a model; pictures, pages and data
            // do not get the switch at all.
            .when(artifact.kind.trainable(), |column| {
                column.child(
                    crate::widgets::train_mark::checkbox("artifact-train-ok", artifact.train_ok)
                        .on_click(cx.listener(move |_, checked, _, cx| {
                            Self::send(
                                ArtifactCommand::SetTrainOk {
                                    id: train_id.clone(),
                                    enabled: *checked,
                                },
                                cx,
                            );
                        })),
                )
            })
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .flex_wrap()
                    .gap(t.space.small)
                    .child(
                        design::button(
                            "artifact-favorite",
                            if artifact.pinned {
                                "Remove from favorites"
                            } else {
                                "Add to favorites"
                            },
                            cx,
                        )
                        .on_click(cx.listener(move |_, _, _, cx| {
                            Self::send(
                                ArtifactCommand::Organize {
                                    id: favorite.id.clone(),
                                    collection: favorite.collection.clone(),
                                    pinned: !favorite.pinned,
                                },
                                cx,
                            );
                        })),
                    )
                    .child(div().w_full().min_w_0().max_w_full().child(
                        Input::new(&self.folder).aria_label("Move to folder (blank for Unfiled)"),
                    ))
                    .child(
                        design::button("artifact-move-folder", "Move to folder", cx).on_click(
                            cx.listener(move |view, _, _, cx| {
                                Self::send(
                                    ArtifactCommand::Organize {
                                        id: organize.id.clone(),
                                        collection: view.folder.read(cx).value().to_string(),
                                        pinned: organize.pinned,
                                    },
                                    cx,
                                );
                            }),
                        ),
                    ),
            );
        let body = if self.editing {
            let edited = artifact.clone();
            v_flex()
                .id("artifact-edit-form")
                .test_support()
                .gap(t.space.small)
                .child(
                    Input::new(&self.title)
                        .id("artifact-edit-title")
                        .aria_label("Name"),
                )
                .child(
                    div()
                        .id("artifact-edit-content")
                        .test_support()
                        .w_full()
                        .child(Textarea::new(&self.content).aria_label("Content")),
                )
                .child(
                    h_flex()
                        .flex_wrap()
                        .gap(t.space.small)
                        .child(
                            design::primary_button(
                                "artifact-edit-save",
                                if self.pending_save.is_some() {
                                    "Saving…"
                                } else {
                                    "Save changes"
                                },
                                cx,
                            )
                            .disabled(self.pending_save.is_some())
                            .on_click(cx.listener(
                                move |view, _, _, cx| {
                                    view.save_edit(&edited, cx);
                                },
                            )),
                        )
                        .child(
                            design::button("artifact-edit-cancel", "Cancel", cx)
                                .disabled(self.pending_save.is_some())
                                .on_click(cx.listener(|view, _, _, cx| {
                                    if !view.confirm_edit_exit(EditExit::Cancel, cx) {
                                        view.editing = false;
                                    }
                                    cx.notify();
                                })),
                        ),
                )
                .children(self.save_error.as_ref().map(|message| {
                    div()
                        .id("artifact-save-error")
                        .test_support()
                        .w_full()
                        .min_w_0()
                        .sovra_text(TextRole::Body, cx)
                        .child(design::paragraph(message.clone()))
                }))
                .into_any_element()
        } else if artifact.kind == ArtifactKind::Project {
            match sovra_core::artifacts::WebsiteProject::parse(&artifact.content) {
                Ok(project) => {
                    let selected = self
                        .project_file
                        .as_ref()
                        .filter(|name| project.files.contains_key(*name))
                        .or_else(|| project.files.keys().next());
                    let mut files = h_flex().w_full().flex_wrap().gap(t.space.small);
                    for (index, name) in project.files.keys().enumerate() {
                        let name = name.clone();
                        let picked = selected == Some(&name);
                        files = files.child(
                            design::button(("artifact-project-file", index), name.clone(), cx)
                                .small()
                                .selected(picked)
                                .toggled(picked)
                                .on_click(cx.listener(move |view, _, _, cx| {
                                    view.project_file = Some(name.clone());
                                    cx.notify();
                                })),
                        );
                    }
                    let source = selected
                        .and_then(|name| project.files.get(name))
                        .cloned()
                        .unwrap_or_default();
                    v_flex()
                        .id("artifact-project-source")
                        .test_support()
                        .w_full()
                        .min_w_0()
                        .gap(t.space.small)
                        .child(files)
                        .child(
                            div()
                                .id("artifact-project-file-preview")
                                .test_support()
                                .role(gpui_kit::Role::Code)
                                .aria_label(bounded_reading(&source))
                                .w_full()
                                .min_w_0()
                                .child(coloured_source("", &source, cx)),
                        )
                        .into_any_element()
                }
                Err(error) => div().child(error).into_any_element(),
            }
        } else {
            open_piece(
                "artifact-preview",
                (
                    "artifact-preview-text",
                    artifact.updated_at.millis().unsigned_abs(),
                ),
                artifact.kind,
                &artifact.language,
                &artifact.content,
                &self.read_as(cx),
                cx,
            )
        };
        let explanation = if artifact.versions.is_empty() {
            info.explanation.to_owned()
        } else {
            format!(
                "{} Edited {} time{} — earlier versions are kept.",
                info.explanation,
                artifact.versions.len(),
                if artifact.versions.len() == 1 {
                    ""
                } else {
                    "s"
                }
            )
        };
        // It is tried, changed and turned on in its own place, not here.
        let open_workflow = (artifact.kind == ArtifactKind::Workflow).then(|| {
            let workflow = WorkflowId::from(artifact.id.as_str());
            h_flex().w_full().min_w_0().child(
                design::primary_button("artifact-open-workflow", "Open workflow", cx)
                    .icon(Icon::new(kind_icon(ArtifactKind::Workflow)))
                    .on_click(cx.listener(move |view, _, _, cx| {
                        if let Some(shell) = view.shell.upgrade() {
                            shell.update(cx, |shell, cx| shell.open_workflow(workflow.clone(), cx));
                        }
                    })),
            )
        });
        // Name and writing lead. Actions and folder controls stay, below the preview,
        // so a short window shows the piece before the button cluster.
        v_flex()
            .id("artifact-detail")
            .test_support()
            .w_full()
            .min_w_0()
            .max_w(t.chat.column_width)
            .gap(t.space.small)
            .when(self.pending_exit.is_some(), |detail| {
                detail.child(
                    v_flex()
                        .id("artifact-unsaved-choice")
                        .test_support()
                        .w_full()
                        .min_w_0()
                        .gap(t.space.small)
                        .p(t.space.medium)
                        .sovra_surface(Surface::Subtle, cx)
                        .child(
                            div()
                                .w_full()
                                .min_w_0()
                                .whitespace_normal()
                                .sovra_text(TextRole::Body, cx)
                                .child(design::paragraph(
                                    "You have unsaved changes. Keep editing, or discard them to continue.",
                                )),
                        )
                        .child(
                            h_flex()
                                .w_full()
                                .min_w_0()
                                .flex_wrap()
                                .gap(t.space.small)
                                .child(
                                    design::primary_button(
                                        "artifact-keep-editing",
                                        "Keep editing",
                                        cx,
                                    )
                                    .on_click(cx.listener(
                                        |view, _, _, cx| {
                                            view.pending_exit = None;
                                            cx.notify();
                                        },
                                    )),
                                )
                                .child(
                                    design::button(
                                        "artifact-discard-changes",
                                        "Discard changes",
                                        cx,
                                    )
                                    .on_click(cx.listener(|view, _, _, cx| view.discard_edit(cx))),
                                ),
                        ),
                )
            })
            .child(
                h_flex().w_full().min_w_0().child(
                    design::button("artifact-back", "← All saved work", cx)
                        .ghost()
                        .disabled(self.pending_save.is_some())
                        .on_click(cx.listener(|view, _, _, cx| view.back_to_library(cx))),
                ),
            )
            .child(
                h_flex()
                    .id("artifact-title")
                    .test_support()
                    .aria_label(artifact.title.clone())
                    .w_full()
                    .gap(t.space.small)
                    .items_start()
                    .min_w_0()
                    .child(Icon::new(kind_icon(artifact.kind)).text_color(cx.theme().primary))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .whitespace_normal()
                            .sovra_text(TextRole::PageTitle, cx)
                            .child(design::paragraph(artifact.title.clone())),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .whitespace_normal()
                    .sovra_text(TextRole::Caption, cx)
                    .text_color(t.text_secondary)
                    .child(design::paragraph(format!(
                        "{} · made by {made_by} · {when}",
                        info.label
                    ))),
            )
            // Above the steps: a long workflow would push it out of sight.
            .children(open_workflow)
            .when(!self.editing, |detail| detail.child(self.project_links(artifact,cx)))
            .child(body)
            .when(!self.editing, |detail| {
                detail.child(
                    div()
                        .w_full()
                        .min_w_0()
                        .whitespace_normal()
                        .sovra_text(TextRole::Caption, cx)
                        .text_color(t.text_secondary)
                        .child(design::paragraph(explanation)),
                )
            })
            .when(!self.editing, |detail| detail.child(actions))
            .children(
                asks_apart.then(|| {
                    use crate::workflow_panel::words;
                    crate::workflow_panel::parts::said(
                        "artifact-delete-history",
                        format!("{} {}", words::what_goes(&artifact.title), words::WHAT_STAYS),
                        gpui_kit::Role::Note,
                        crate::workflow_panel::parts::Tone::Plain,
                        cx,
                    )
                }),
            )
            .children(
                self.build_status(&artifact.id, cx)
                    .map(|message| {
                        div()
                            .w_full()
                            .min_w_0()
                            .whitespace_normal()
                            .child(design::paragraph(message))
                    }),
            )
            .children(self.share_feedback(share_status, cx))
            .when(!self.editing, |detail| detail.child(organization))
    }

    /// The line under the actions: an error, what just happened, or where it stands.
    fn share_feedback(
        &self,
        status: Option<String>,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let t = design::tokens(cx);
        let pending = if self
            .pending_share
            .as_ref()
            .is_some_and(|p| self.open.as_ref() == Some(&p.local_id))
        {
            Some("Sharing… Waiting for this computer to save the shared artifact.")
        } else if self.pending_keep.as_ref().is_some_and(|p| {
            self.open_shared
                .is_some_and(|id| id.to_hex() == p.source.shared_from)
        }) {
            Some("Saving your copy…")
        } else if self.pending_withdraw.is_some() && self.pending_withdraw == self.open_shared {
            Some("Stopping sharing… Waiting for confirmation.")
        } else {
            None
        };
        let notice = pending
            .map(str::to_owned)
            .or_else(|| self.share_notice.clone());
        let (text, colour) = match (&self.share_error, &notice, status) {
            (Some(error), _, _) => (error.clone(), cx.theme().danger),
            (None, Some(notice), _) => (notice.clone(), t.text_secondary),
            (None, None, Some(status)) => (status, t.text_secondary),
            (None, None, None) => return None,
        };
        Some(
            div()
                .id("artifact-share-feedback")
                .role(gpui_kit::Role::Status)
                .aria_label(text.clone())
                .test_support()
                .whitespace_normal()
                .sovra_text(TextRole::Caption, cx)
                .text_color(colour)
                .child(text),
        )
    }

    /// Someone's shared artifact: read it, keep a copy, or stop sharing it.
    fn shared_detail(
        &self,
        artifact: &Rc<SharedArtifact>,
        may_withdraw: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let t = design::tokens(cx);
        let info = artifact.kind.info();
        let when = format_relative_time(artifact.shared_at, now());
        let from = if artifact.computer.is_empty() {
            String::new()
        } else {
            format!(" from {}", artifact.computer)
        };
        let note = match artifact.status {
            DetailStatus::Disputed { .. } => Some(
                "Two people changed this at the same time, so both versions are kept. Keep a copy of the one you want, or share one that combines them.",
            ),
            DetailStatus::Replaced { .. } => Some("There's a newer version of this in the group."),
            DetailStatus::Withdrawn => {
                Some("This was taken back. Helpers and the group list no longer show it.")
            }
            DetailStatus::Redacted => Some("Its words were erased on every computer."),
            DetailStatus::Current => None,
        };
        let copied = artifact.clone();
        let kept = artifact.clone();
        let id = artifact.id;
        let my_copy = self.my_copy_of(id, cx);
        let mut actions = h_flex()
            .id("shared-artifact-actions")
            .w_full()
            .min_w_0()
            .flex_wrap()
            .gap(t.space.small)
            .child(
                design::button("shared-artifact-copy", "Copy", cx)
                    .icon(Icon::new(IconName::Copy))
                    .on_click(move |_, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(
                            copied.content.to_string(),
                        ));
                    }),
            );
        actions = match my_copy {
            Some(local) => actions.child(
                design::primary_button("shared-artifact-open-copy", "Open my copy", cx)
                    .icon(Icon::new(IconName::FileText))
                    .on_click(cx.listener(move |view, _, _, cx| view.show(&local, cx))),
            ),
            None => actions.child(
                design::primary_button("shared-artifact-keep", "Keep a copy", cx)
                    .disabled(self.pending_keep.is_some())
                    .icon(Icon::new(IconName::Download))
                    .on_click(cx.listener(move |view, _, _, cx| view.keep_copy(&kept, cx))),
            ),
        };
        if may_withdraw && artifact.is_latest() {
            actions = actions.child(
                design::button(
                    "shared-artifact-withdraw",
                    if self.confirm_withdraw {
                        "Click again to stop sharing"
                    } else {
                        "Stop sharing"
                    },
                    cx,
                )
                .ghost()
                .disabled(self.pending_withdraw.is_some())
                .on_click(cx.listener(move |view, _, _, cx| {
                    if view.pending_withdraw.is_some() {
                        return;
                    }
                    if view.confirm_withdraw {
                        let sent = cx
                            .global::<RuntimeClient>()
                            .0
                            .send(Command::Group(GroupCommand::Withdraw { detail: id }));
                        view.confirm_withdraw = false;
                        view.share_notice = None;
                        if sent.is_ok() {
                            view.pending_withdraw = Some(id);
                            view.share_error = None;
                            view.wait_for_answer(cx);
                        } else {
                            view.share_error = Some("Couldn't stop sharing. Try again.".into());
                        }
                    } else {
                        view.confirm_withdraw = true;
                    }
                    cx.notify();
                })),
            );
        }
        let preview = open_piece(
            "shared-artifact-preview",
            (
                "shared-artifact-preview-text",
                artifact.shared_at.millis().unsigned_abs(),
            ),
            artifact.kind,
            &artifact.language,
            &artifact.content,
            &self.read_as(cx),
            cx,
        );
        v_flex()
            .id("shared-artifact-detail")
            .test_support()
            .w_full()
            .min_w_0()
            .max_w(t.chat.column_width)
            .gap(t.space.small)
            .child(
                h_flex().w_full().min_w_0().child(
                    design::button("shared-artifact-back", "← All artifacts", cx)
                        .ghost()
                        .on_click(cx.listener(|view, _, _, cx| view.back_to_library(cx))),
                ),
            )
            .child(
                h_flex()
                    .w_full()
                    .gap(t.space.small)
                    .items_start()
                    .min_w_0()
                    .child(Icon::new(kind_icon(artifact.kind)).text_color(cx.theme().primary))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .whitespace_normal()
                            .sovra_text(TextRole::PageTitle, cx)
                            .child(design::paragraph(artifact.title.clone())),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .whitespace_normal()
                    .sovra_text(TextRole::Caption, cx)
                    .text_color(t.text_secondary)
                    .child(design::paragraph(format!(
                        "{} · shared by {}{from} · {when}",
                        info.label, artifact.shared_by
                    ))),
            )
            .child(preview)
            .children(note.map(|note| {
                div()
                    .id("shared-artifact-note")
                    .test_support()
                    .w_full()
                    .min_w_0()
                    .whitespace_normal()
                    .sovra_text(TextRole::Body, cx)
                    .text_color(t.text_secondary)
                    .child(design::paragraph(note))
            }))
            .child(actions)
            .children(self.share_feedback(None, cx))
    }
}

/// "Shared in <group>": the latest version of each artifact people shared.
fn shared_section(
    glance: &GroupGlance,
    now: Timestamp,
    cx: &mut Context<ArtifactsView>,
) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    v_flex()
        .id("shared-artifacts")
        .test_support()
        .w_full()
        .gap(t.space.small)
        .child(
            div()
                .sovra_text(TextRole::SectionTitle, cx)
                .child(format!("Shared in {}", glance.name)),
        )
        .child(
            div()
                .whitespace_normal()
                .sovra_text(TextRole::Caption, cx)
                .text_color(t.text_secondary)
                .child("Things people in your group shared. Open one to read it or keep a copy."),
        )
        .child(
            h_flex()
                .id("shared-artifact-grid")
                .w_full()
                .flex_wrap()
                .gap(t.space.medium)
                .children(
                    glance
                        .cards
                        .iter()
                        .enumerate()
                        .map(|(index, card)| shared_card(card, index, now, cx)),
                ),
        )
}

fn shared_card(
    card: &SharedCard,
    index: usize,
    now: Timestamp,
    cx: &mut Context<ArtifactsView>,
) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let id = card.id;
    let mut caption = format!(
        "{} · shared by {} · {}",
        card.kind.label(),
        card.shared_by,
        format_relative_time(card.shared_at, now)
    );
    if card.two_versions {
        caption.push_str(" · two versions");
    }
    if let Some(label) = &card.space_label {
        caption.push_str(" · ");
        caption.push_str(&label.to_lowercase());
    }
    v_flex()
        .id(("shared-artifact-card", index))
        .test_support()
        .prefer_width(t.layout.card_min_width)
        .max_w(t.layout.card_max_width)
        .gap(t.space.small)
        .p(t.space.medium)
        .sovra_surface(Surface::Glass, cx)
        .child(
            h_flex()
                .gap(t.space.small)
                .items_center()
                .min_w_0()
                .child(Icon::new(kind_icon(card.kind)).text_color(cx.theme().primary))
                .child(
                    div()
                        .id(("shared-artifact-title", index))
                        .test_support()
                        .role(gpui_kit::Role::Note)
                        .aria_label(card.title.clone())
                        .min_w_0()
                        .flex_1()
                        .sovra_text(TextRole::SectionTitle, cx)
                        .text_ellipsis()
                        .child(card.title.clone()),
                ),
        )
        .child(
            div()
                .id(("shared-artifact-meta", index))
                .test_support()
                .role(gpui_kit::Role::Note)
                .aria_label(caption.clone())
                .sovra_text(TextRole::Caption, cx)
                .text_color(t.text_secondary)
                .child(caption),
        )
        .child(render_card_blurb(
            ("shared-artifact-blurb", index),
            &card.blurb,
            cx,
        ))
        .child(
            h_flex().child(
                design::button(("shared-artifact-open", index), "Open", cx)
                    .small()
                    .accessibility_label(format!("Open {}", card.title))
                    .on_click(cx.listener(move |view, _, _, cx| view.show_shared(id, cx))),
            ),
        )
}

/// Title plus a short description. Caption size keeps the sentence to a couple
/// of lines so the cards below it can share the first view.
fn library_header(cx: &mut Context<ArtifactsView>) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    v_flex()
        .w_full()
        .min_w_0()
        .gap(t.space.compact)
        .child(
            div()
                .w_full()
                .min_w_0()
                .whitespace_normal()
                .sovra_text(TextRole::PageTitle, cx)
                .child(design::paragraph("Artifacts").id("page-title")),
        )
        .child(
            div()
                .w_full()
                .min_w_0()
                .whitespace_normal()
                .sovra_text(TextRole::Caption, cx)
                .text_color(t.text_secondary)
                .child(
                    design::paragraph(
                        "Find saved work, project documents, notes, meetings and recordings.",
                    )
                    .id("page-description"),
                ),
        )
}

fn empty_state(cx: &mut Context<ArtifactsView>) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    v_flex()
        .id("artifacts-empty")
        .test_support()
        .w_full()
        .min_w_0()
        .max_w(t.layout.reading_width)
        .gap(t.space.small)
        .p(t.space.large)
        .sovra_surface(Surface::Subtle, cx)
        .child(Icon::new(IconName::LibraryBig).text_color(cx.theme().primary))
        .child(
            div()
                .w_full()
                .min_w_0()
                .whitespace_normal()
                .sovra_text(TextRole::SectionTitle, cx)
                .child(design::paragraph("Nothing saved yet")),
        )
        .child(
            div()
                .w_full()
                .min_w_0()
                .whitespace_normal()
                .sovra_text(TextRole::Body, cx)
                .text_color(t.text_secondary)
                .child(design::paragraph(
                    "Press Save under a reply, or add a file, note or recording in Projects. It will appear here.",
                )),
        )
        .child(
            h_flex().flex_wrap().child(
                design::primary_button("artifacts-open-chat", "Open chat", cx)
                    .on_click(cx.listener(|view, _, window, cx| {
                        if let Some(shell) = view.shell.upgrade() {
                            shell.update(cx, |shell, cx| shell.open_regular_chat(window, cx));
                        }
                    })),
            ),
        )
}

fn artifact_card(
    artifact: &Artifact,
    projects: &[&sovra_core::projects::Project],
    index: usize,
    now: Timestamp,
    read_as: &ReadAs,
    cx: &Context<ArtifactsView>,
) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let id = artifact.id.clone();
    let details = artifact.id.clone();
    let is_screen = artifact.kind == ArtifactKind::Screen;
    let unkept =
        is_screen && artifact.source.message_id == sovra_core::screens::UNKEPT_SCREEN_MESSAGE;
    let made_by = if artifact.source.author.is_empty() {
        "You".to_owned()
    } else {
        artifact.source.author.clone()
    };
    let folder = if artifact.collection.is_empty() {
        "Unfiled"
    } else {
        &artifact.collection
    };
    let meta = format!(
        "{} · {made_by} · {}",
        artifact.kind.label(),
        format_relative_time(artifact.updated_at, now)
    );
    let folder_meta = format!(
        "{}{}{}",
        if artifact.pinned { "Favorite · " } else { "" },
        if artifact.train_ok && artifact.kind.trainable() {
            "OK to train on · "
        } else {
            ""
        },
        folder
    );
    v_flex()
        .id(("artifact-card", index))
        .test_support()
        .prefer_width(t.layout.card_min_width)
        .max_w(t.layout.card_max_width)
        .gap(t.space.small)
        .p(t.space.medium)
        .sovra_surface(Surface::Glass, cx)
        .child(
            h_flex()
                .gap(t.space.small)
                .items_center()
                .min_w_0()
                .child(Icon::new(kind_icon(artifact.kind)).text_color(cx.theme().primary))
                .child(
                    div()
                        .id(("artifact-card-title", index))
                        .test_support()
                        .role(gpui_kit::Role::Note)
                        .aria_label(artifact.title.clone())
                        .min_w_0()
                        .flex_1()
                        .sovra_text(TextRole::SectionTitle, cx)
                        .text_ellipsis()
                        .child(artifact.title.clone()),
                ),
        )
        .child(
            div()
                .id(("artifact-card-meta", index))
                .test_support()
                .role(gpui_kit::Role::Note)
                .aria_label(meta.clone())
                .sovra_text(TextRole::Caption, cx)
                .text_color(t.text_secondary)
                .child(meta),
        )
        .children(projects::project_caption(projects, index, cx))
        .child(render_card_blurb(
            ("artifact-blurb", index),
            &card_blurb(
                artifact.kind,
                &artifact.language,
                &artifact.content,
                read_as,
                || artifact.preview(),
            ),
            cx,
        ))
        .children(unkept.then(|| {
            let text = "Not kept yet. Open it and press Keep, or it goes after 7 days.";
            div()
                .id(("artifact-unkept", index))
                .test_support()
                .role(gpui_kit::Role::Note)
                .aria_label(text)
                .sovra_text(TextRole::Caption, cx)
                .child(text)
        }))
        .child(
            div()
                .id(("artifact-card-folder", index))
                .test_support()
                .role(gpui_kit::Role::Note)
                .aria_label(folder_meta.clone())
                .sovra_text(TextRole::Caption, cx)
                .child(folder_meta),
        )
        .child(
            h_flex()
                .flex_wrap()
                .gap(t.space.compact)
                .child(
                    design::button(("artifact-open", index), "Open", cx)
                        .small()
                        .accessibility_label(format!("Open {}", artifact.title))
                        .on_click(cx.listener(move |view, _, _, cx| {
                            // A screen is for using, so it opens live, not as a file.
                            match view.shell.upgrade().filter(|_| is_screen) {
                                Some(shell) => {
                                    shell.update(cx, |shell, cx| shell.open_screen(&id, cx));
                                }
                                None => view.show(&id, cx),
                            }
                        })),
                )
                .children(is_screen.then(|| {
                    design::button(("artifact-details", index), "Details", cx)
                        .ghost()
                        .small()
                        .accessibility_label(format!("Details of {}", artifact.title))
                        .on_click(cx.listener(move |view, _, _, cx| view.show(&details, cx)))
                })),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A workflow is told from every other kind of saved work at a glance, a
    /// diagram included, which is the kind it looks most like.
    #[test]
    fn a_workflow_has_an_icon_no_other_kind_of_saved_work_uses() {
        let workflow = kind_icon(ArtifactKind::Workflow).path();
        for info in KINDS {
            if info.kind != ArtifactKind::Workflow {
                assert_ne!(kind_icon(info.kind).path(), workflow, "{}", info.label);
            }
        }
    }
}

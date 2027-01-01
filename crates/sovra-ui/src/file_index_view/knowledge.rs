//! The links Sovra saved between people, places, things and files, as plain
//! sentences. They are read from this computer, and no model is asked.
//!
//! A person types or chooses a kind, and the list follows. One link opens beside
//! the list where the page has the room, and in its place otherwise.

use std::time::Duration;

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    Icon,
    button::{Button, ButtonVariants as _},
    checkbox::Checkbox,
    h_flex,
    input::{Input, InputEvent, InputState},
    popover::Popover,
    v_flex,
};
use gpui_kit::{
    AnyElement, AppContext as _, Context, Entity, FocusHandle, InteractiveElement as _,
    IntoElement, KeyDownEvent, ParentElement as _, Rems, Role, SharedString,
    StatefulInteractiveElement as _, Styled as _, Task, TestSupportExt as _, Window, div,
    prelude::FluentBuilder as _,
};
use sovra_core::file_index::{
    EvidenceTier, IndexEvent, IndexState, PassageRef,
    graph::{GraphEndpoint, GraphPage, GraphQuery, GraphRelation, RelationKind},
    ontology::group_digits,
};

use super::FileIndexView;
use crate::design::{self, SovraStyled as _, TextRole};
use crate::knowledge_view::KnowledgePlace;
use crate::knowledge_view::parts::{file_name, joining, thing_icon};
use crate::projects_view::parts;
use crate::shell::Shell;

mod opened;

/// How long a person stops typing before the list follows.
const AFTER_TYPING: Duration = Duration::from_millis(300);
/// How many steps **Back** can go.
const STEPS: usize = 32;
/// The longest text a search takes, in bytes.
const LONGEST: usize = 240;

pub(crate) struct KnowledgeView {
    search: Entity<InputState>,
    _search: gpui_kit::Subscription,
    /// The link that is open.
    selected: Option<String>,
    /// What was asked before, for **Back**.
    trail: Vec<GraphQuery>,
    /// What the list showed before the question that is on its way. It stays in
    /// sight until the answer is there, so the page does not jump while typing.
    kept: Option<GraphPage>,
    /// Waits for a person to stop typing.
    wait: Option<Task<()>>,
    /// The list of kinds to choose from is open.
    kinds_open: bool,
    kinds_focus: FocusHandle,
}

impl KnowledgeView {
    pub(super) fn new(window: &mut Window, cx: &mut Context<Shell>) -> Self {
        let search = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Find a person, a project or a word")
        });
        let subscription = cx.subscribe_in(
            &search,
            window,
            |shell, _, event: &InputEvent, _, cx| match event {
                InputEvent::Change => shell.link_words_changed(cx),
                InputEvent::PressEnter { .. } => shell.search_file_knowledge(cx),
                _ => {}
            },
        );
        Self {
            search,
            _search: subscription,
            selected: None,
            trail: vec![],
            kept: None,
            wait: None,
            kinds_open: false,
            kinds_focus: cx.focus_handle(),
        }
    }
}

impl FileIndexView {
    /// Whether the list may be read again without taking something away that a
    /// person is reading.
    pub(crate) fn can_refresh_relationships(&self) -> bool {
        self.opened_link().is_none()
            && self.state.knowledge_browser.evidence_id.is_none()
            && self.state.knowledge_browser.query.before.is_none()
    }

    /// What the list shows: the answer, or the one before while the next is on
    /// its way.
    fn links(&self) -> Option<&GraphPage> {
        let browser = &self.state.knowledge_browser;
        browser
            .page
            .as_ref()
            .or_else(|| self.knowledge.kept.as_ref().filter(|_| browser.loading))
    }

    /// Called before the shell takes in an event. Some events make it read the
    /// list again, and what is listed stays in sight until the answer is there.
    pub(crate) fn keep_links_through(&mut self, event: &IndexEvent) {
        let browser = &self.state.knowledge_browser;
        if browser.loading {
            return;
        }
        self.knowledge.kept = matches!(
            event,
            IndexEvent::Discoveries(Ok(_)) | IndexEvent::KnowledgeReviewed { accepted: true, .. }
        )
        .then(|| browser.page.clone())
        .flatten();
    }

    /// The link that is open, when the list still has it.
    fn opened_link(&self) -> Option<(&GraphPage, &GraphRelation)> {
        let id = self.knowledge.selected.as_ref()?;
        let page = self.links()?;
        page.relations
            .iter()
            .find(|link| link.id == *id)
            .map(|link| (page, link))
    }

    /// Whether one link takes the page of the list, because there is no room
    /// beside it.
    pub(crate) fn one_link_alone(&self, beside: bool) -> bool {
        !beside && self.opened_link().is_some()
    }
}

impl Shell {
    pub(crate) fn browse_file_knowledge(
        &mut self,
        query: GraphQuery,
        remember: bool,
        cx: &mut Context<Self>,
    ) {
        let asked = self.file_index.state.knowledge_browser.query.clone();
        let trail = &mut self.file_index.knowledge.trail;
        if remember && asked != query {
            // Undoing a choice by hand is a step back, not one more step.
            if trail.last() == Some(&query) {
                trail.pop();
            } else {
                if trail.len() == STEPS {
                    trail.remove(0);
                }
                trail.push(asked);
            }
        }
        self.ask_for_links(query, cx);
        self.back_to_top_of(KnowledgePlace::Map);
    }

    fn ask_for_links(&mut self, query: GraphQuery, cx: &mut Context<Self>) {
        let browser = &mut self.file_index.state.knowledge_browser;
        let view = &mut self.file_index.knowledge;
        if browser.page.is_some() || !browser.loading {
            view.kept = browser.page.take();
        }
        view.selected = None;
        view.wait = None;
        if let Some(command) = browser.browse(query) {
            self.index_command(command, cx);
        }
        cx.notify();
    }

    /// Called after the shell took in an event: the list is read again when the
    /// event changed what it shows, and the newest question is asked when the
    /// one before it got its answer.
    pub(crate) fn links_after_event(&mut self, changed: bool, cx: &mut Context<Self>) {
        let browser = &mut self.file_index.state.knowledge_browser;
        let command = if changed {
            browser.browse(browser.query.clone())
        } else {
            browser.next_question()
        };
        if let Some(command) = command {
            self.index_command(command, cx);
        }
    }

    /// Shows only the links of one kind, and starts again with no words.
    pub(crate) fn filter_by_relationship_type(
        &mut self,
        relation: RelationKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.clear_link_words(window, cx);
        let before = &self.file_index.state.knowledge_browser.query;
        let query = GraphQuery {
            relation: Some(relation),
            include_stale: before.include_stale,
            include_superseded: before.include_superseded,
            ..Default::default()
        };
        self.browse_file_knowledge(query, true, cx);
    }

    /// Shows the links of one kind, or of all, among those that have the words
    /// a person typed.
    fn choose_kind_of_link(&mut self, kind: Option<RelationKind>, cx: &mut Context<Self>) {
        self.file_index.knowledge.kinds_open = false;
        let query = GraphQuery {
            relation: kind,
            before: None,
            entity_id: None,
            direction: sovra_core::file_index::graph::GraphDirection::Either,
            hops: 1,
            ..self.file_index.state.knowledge_browser.query.clone()
        };
        self.browse_file_knowledge(query, true, cx);
    }

    fn clear_link_words(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.file_index
            .knowledge
            .search
            .update(cx, |input, cx| input.set_value("", window, cx));
    }

    /// Everything again: no words, no kind and no one thing.
    fn show_all_links(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.clear_link_words(window, cx);
        self.browse_file_knowledge(GraphQuery::default(), true, cx);
    }

    fn step_back_in_links(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(query) = self.file_index.knowledge.trail.pop() {
            self.file_index.knowledge.search.update(cx, |input, cx| {
                input.set_value(query.text.clone().unwrap_or_default(), window, cx);
            });
            self.browse_file_knowledge(query, false, cx);
        }
    }

    /// The words in the box, as long as a search may be.
    fn link_words(&self, cx: &Context<Self>) -> Option<String> {
        let typed = self.file_index.knowledge.search.read(cx).value();
        let typed = typed.trim();
        let words = typed[..typed.floor_char_boundary(LONGEST)].trim_end();
        (!words.is_empty()).then(|| words.to_owned())
    }

    fn link_words_changed(&mut self, cx: &mut Context<Self>) {
        if self.link_words(cx) == self.file_index.state.knowledge_browser.query.text {
            self.file_index.knowledge.wait = None;
            return;
        }
        self.file_index.knowledge.wait = Some(cx.spawn(async move |shell, cx| {
            cx.background_executor().timer(AFTER_TYPING).await;
            // The window may be gone, and then nobody waits for it.
            let _ = shell.update(cx, Self::search_file_knowledge);
        }));
    }

    fn search_file_knowledge(&mut self, cx: &mut Context<Self>) {
        self.file_index.knowledge.wait = None;
        let text = self.link_words(cx);
        let browser = &self.file_index.state.knowledge_browser;
        let asked = &browser.query;
        if text == asked.text && browser.error.is_none() && (browser.loading || text.is_some()) {
            return;
        }
        // One step back leads to before the first letter, not to the letter before.
        let begins = asked.text.is_none() || asked.before.is_some();
        let query = GraphQuery {
            text,
            before: None,
            entity_id: None,
            direction: sovra_core::file_index::graph::GraphDirection::Either,
            hops: 1,
            ..asked.clone()
        };
        let ends = query.text.is_none();
        self.browse_file_knowledge(query, begins || ends, cx);
    }

    /// Reads the links when the page is opened, and again when folders changed.
    /// What a person is reading stays where it is.
    pub(crate) fn load_saved_relationships(&mut self, cx: &mut Context<Self>) {
        let state = &self.file_index.state.knowledge_browser;
        if !state.loading && self.file_index.can_refresh_relationships() {
            self.ask_for_links(state.query.clone(), cx);
        }
    }

    fn close_link(&mut self, cx: &mut Context<Self>) {
        self.file_index.knowledge.selected = None;
        self.file_index.state.knowledge_browser.close_evidence();
        cx.notify();
    }
}

/// The links: a search box, one control for what is listed, and the list.
pub(crate) fn render(shell: &Shell, cx: &mut Context<Shell>) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let beside = shell.knowledge_map.place.has_room_beside();
    let opened = shell
        .file_index
        .opened_link()
        .map(|(page, link)| opened::render(shell, page, link, beside, cx));
    let panel = v_flex()
        .id("knowledge-saved-browser")
        .test_support()
        .role(Role::Group)
        .aria_label("Links")
        // What holds the keyboard when the line that was pressed is gone.
        .focusable()
        .on_key_down(cx.listener(|shell, event: &KeyDownEvent, _, cx| {
            if event.keystroke.key == "escape" && shell.file_index.opened_link().is_some() {
                shell.close_link(cx);
                cx.stop_propagation();
            }
        }))
        .w_full()
        .min_w_0()
        .gap(t.space.small);
    match opened {
        Some(opened) if !beside => panel.child(opened).into_any_element(),
        opened => panel
            .child(
                v_flex()
                    .w_full()
                    .min_w_0()
                    .px(t.space.small)
                    .child(parts::section_title("knowledge-saved-title", "Links", cx))
                    .child(parts::caption(
                        "knowledge-saved-about",
                        "How people, places and things in your files belong together. Open one to see the wording it comes from.",
                        cx,
                    )),
            )
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .flex_wrap()
                    .items_center()
                    .gap(t.space.small)
                    .child(
                        div()
                            .id("knowledge-saved-search")
                            .test_support()
                            .flex_1()
                            .min_w(t.layout.filter_width)
                            .child(
                                Input::new(&shell.file_index.knowledge.search)
                                    .prefix(
                                        Icon::new(IconName::Search).text_color(t.text_secondary),
                                    )
                                    .cleanable(true)
                                    .aria_label("Find a link"),
                            ),
                    )
                    .child(what_is_listed(shell, cx)),
            )
            .children(showing(shell, cx))
            .children(step_back(shell, cx))
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .items_start()
                    .gap(t.space.large)
                    .child(list(shell, cx))
                    .children(opened),
            )
            .into_any_element(),
    }
}

/// The one control for what the list shows. Its menu has every kind of link
/// that was found, and what is left out of the list on its own.
fn what_is_listed(shell: &Shell, cx: &mut Context<Shell>) -> AnyElement {
    let t = design::tokens(cx);
    let view = &shell.file_index.knowledge;
    let words = shell
        .file_index
        .state
        .knowledge_browser
        .query
        .relation
        .as_ref()
        .map_or_else(
            || "All links".to_owned(),
            |kind| format!("“{}”", joining(kind)),
        );
    let button = design::calm_button("knowledge-saved-kinds", words.clone(), cx)
        .track_focus(&view.kinds_focus)
        .icon(IconName::ListFilter)
        .dropdown_caret(true)
        .max_w_full()
        .toggled(view.kinds_open)
        .accessibility_label(format!("Choose what is listed. Now: {words}"));
    let shell_view = cx.entity().downgrade();
    let focus = view.kinds_focus.clone();
    let tallest = design::fit_within(
        shell.window_rems.1,
        Rems(t.layout.popover_reserve.0 + t.layout.control_height.0),
        t.layout.notification_panel_max_height,
    );
    Popover::new("knowledge-saved-kinds-menu")
        .anchor(gpui_kit::Anchor::TopRight)
        .open(view.kinds_open)
        .on_open_change(cx.listener(move |shell, open: &bool, window, cx| {
            shell.file_index.knowledge.kinds_open = *open;
            if !*open {
                focus.focus(window, cx);
            }
            cx.notify();
        }))
        .trigger(button)
        .content(move |_, _, cx| {
            let sheet = shell_view
                .update(cx, |shell, cx| kinds(shell, tallest, cx))
                .unwrap_or_else(|_| div().into_any_element());
            parts::floating("knowledge-saved-popup", sheet)
        })
        .into_any_element()
}

fn kinds(shell: &Shell, tallest: Rems, cx: &mut Context<Shell>) -> AnyElement {
    let t = design::tokens(cx);
    let query = &shell.file_index.state.knowledge_browser.query;
    let mut found = shell
        .file_index
        .state
        .discoveries
        .as_ref()
        .and_then(|report| report.as_ref().ok())
        .map(|report| {
            report
                .predicates
                .iter()
                .map(|(kind, count)| (kind.clone(), Some(*count)))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    // What is chosen can always be seen in the menu, also when it came from elsewhere.
    if let Some(kind) = &query.relation
        && !found.iter().any(|(one, _)| one == kind)
    {
        found.push((kind.clone(), None));
    }
    let row =
        |id: gpui_kit::ElementId, words: String, chosen: bool, cx: &Context<Shell>| -> Button {
            design::menu_row(id, None, words, cx)
                .px(t.space.small)
                .min_h(t.layout.compact_control_height)
                .when(chosen, |row| row.bg(t.nav_active_background))
                .toggled(chosen)
        };
    let mut sheet = v_flex()
        .id("knowledge-saved-types")
        .test_support()
        .role(Role::Group)
        .aria_label("What is listed")
        .w(t.layout.composer_menu_width)
        .max_h(tallest)
        .min_h_0()
        .overflow_y_scroll()
        .gap(t.space.hair)
        .child(design::in_sight(
            row(
                "knowledge-type-all".into(),
                "All links".into(),
                query.relation.is_none(),
                cx,
            )
            .on_click(cx.listener(|shell, _, _, cx| shell.choose_kind_of_link(None, cx))),
        ));
    for (index, (kind, count)) in found.into_iter().enumerate() {
        let words = count.map_or_else(
            || joining(&kind),
            |count| format!("{} · {}", joining(&kind), group_digits(count)),
        );
        sheet = sheet.child(design::in_sight(
            row(
                ("knowledge-type", index).into(),
                words,
                query.relation.as_ref() == Some(&kind),
                cx,
            )
            .on_click(cx.listener(move |shell, _, _, cx| {
                shell.choose_kind_of_link(Some(kind.clone()), cx);
            })),
        ));
    }
    let option = |id: &'static str,
                  words: &'static str,
                  on: bool,
                  choose: fn(&mut GraphQuery, bool),
                  cx: &mut Context<Shell>| {
        Checkbox::new(id)
            .cursor_pointer()
            .label(words)
            .checked(on)
            .on_click(cx.listener(move |shell, on: &bool, _, cx| {
                let mut query = GraphQuery {
                    before: None,
                    ..shell.file_index.state.knowledge_browser.query.clone()
                };
                choose(&mut query, *on);
                shell.browse_file_knowledge(query, true, cx);
            }))
    };
    sheet
        .child(
            v_flex()
                .w_full()
                .min_w_0()
                .gap(t.space.small)
                .px(t.space.small)
                .pt(t.space.small)
                .child(option(
                    "knowledge-saved-stale",
                    "Also from files that changed since",
                    query.include_stale,
                    |query, on| query.include_stale = on,
                    cx,
                ))
                .child(option(
                    "knowledge-saved-history",
                    "Also links that were replaced",
                    query.include_superseded,
                    |query, on| query.include_superseded = on,
                    cx,
                )),
        )
        .into_any_element()
}

/// What the list is narrowed to, said as soon as it is, and the way out of it.
fn showing(shell: &Shell, cx: &mut Context<Shell>) -> Option<AnyElement> {
    let t = design::tokens(cx);
    let query = &shell.file_index.state.knowledge_browser.query;
    let thing = query.entity_id.as_ref().map(|id| {
        shell
            .file_index
            .links()
            .and_then(|page| page.entities.iter().find(|one| one.id == *id))
            .map_or("one thing", |one| one.label.as_str())
    });
    let (id, words) = match (&query.relation, thing) {
        (Some(kind), None) => (
            "knowledge-current-predicate",
            format!("Showing only links that say “{}”.", joining(kind)),
        ),
        (Some(kind), Some(thing)) => (
            "knowledge-current-predicate",
            format!("Showing what follows from {thing} by “{}”.", joining(kind)),
        ),
        (None, Some(thing)) => (
            "knowledge-saved-filter",
            format!("Showing everything that is linked with {thing}."),
        ),
        (None, None) => return None,
    };
    let comes = SharedString::from(format!("knowledge-showing-{words}"));
    Some(
        h_flex()
            .relative()
            .w_full()
            .min_w_0()
            .flex_wrap()
            .items_center()
            .gap(t.space.small)
            .px(t.space.small)
            .child(
                design::announced(
                    div()
                        .id(id)
                        .test_support()
                        .role(Role::Status)
                        .aria_label(words.clone()),
                )
                .min_w_0()
                .whitespace_normal()
                .sovra_text(TextRole::Detail, cx)
                .child(design::paragraph(words)),
            )
            .child(everything(cx))
            // A kind can be chosen further down the page.
            .child(design::library::comes_into_sight(
                comes,
                [&shell.knowledge_scroll],
            ))
            .into_any_element(),
    )
}

/// The press that ends every choice. It shows where the choice is told.
fn everything(cx: &mut Context<Shell>) -> impl IntoElement + use<> {
    design::in_sight(
        design::text_button("knowledge-saved-reset", "Show all links", cx)
            .on_click(cx.listener(|shell, _, window, cx| shell.show_all_links(window, cx))),
    )
}

/// Whether **Back** leads to the page before and not to another question.
fn page_before(shell: &Shell) -> bool {
    let first = |query: &GraphQuery| GraphQuery {
        before: None,
        ..query.clone()
    };
    shell
        .file_index
        .knowledge
        .trail
        .last()
        .is_some_and(|last| first(last) == first(&shell.file_index.state.knowledge_browser.query))
}

/// The way back to what was listed before. A page before this one is reached
/// from the end of the list.
fn step_back(shell: &Shell, cx: &mut Context<Shell>) -> Option<AnyElement> {
    if shell.file_index.knowledge.trail.is_empty() || page_before(shell) {
        return None;
    }
    Some(
        design::in_sight(
            design::quiet_button(
                "knowledge-saved-back",
                Some(IconName::ChevronLeft),
                "Back",
                None,
                cx,
            )
            .self_start()
            .mx_0()
            .accessibility_label("Back to what was listed before")
            .on_click(cx.listener(|shell, _, window, cx| shell.step_back_in_links(window, cx))),
        )
        .into_any_element(),
    )
}

fn list(shell: &Shell, cx: &mut Context<Shell>) -> AnyElement {
    let t = design::tokens(cx);
    let browser = &shell.file_index.state.knowledge_browser;
    let here = shell.file_index.opened_link().map(|(_, link)| &link.id);
    let mut column = v_flex()
        .id("knowledge-saved-list")
        .test_support()
        .flex_1()
        .min_w_0()
        .gap(t.space.small);
    if browser.loading {
        column = column.child(told("knowledge-saved-loading", "Looking up the links…", cx));
    }
    if let Some(error) = &browser.error {
        return column
            .child(parts::problem(
                "knowledge-saved-error",
                plain_problem(error),
                Some(
                    design::calm_button("knowledge-saved-retry", "Try again", cx)
                        .on_click(cx.listener(|shell, _, _, cx| {
                            let query = shell.file_index.state.knowledge_browser.query.clone();
                            shell.browse_file_knowledge(query, false, cx);
                        }))
                        .into_any_element(),
                ),
                cx,
            ))
            .into_any_element();
    }
    let Some(page) = shell.file_index.links() else {
        return column.into_any_element();
    };
    if page.relations.is_empty() {
        column = column.child(nothing(shell, page, cx));
    }
    let zone = shell.state.local_zone_or_utc();
    let lines = page
        .relations
        .iter()
        .enumerate()
        .map(|(index, link)| line(index, page, link, here == Some(&link.id), &zone, cx))
        .collect::<Vec<_>>();
    column = column.child(
        v_flex()
            .w_full()
            .min_w_0()
            .gap(t.space.hair)
            .children(lines),
    );
    let before = page_before(shell);
    let next = page.next.clone();
    if before || next.is_some() {
        column = column.child(
            h_flex()
                .w_full()
                .min_w_0()
                .flex_wrap()
                .gap(t.space.small)
                .px(t.space.small)
                .children(before.then(|| {
                    design::in_sight(
                        design::calm_button("knowledge-saved-back", "Previous page", cx).on_click(
                            cx.listener(|shell, _, window, cx| {
                                shell.step_back_in_links(window, cx);
                            }),
                        ),
                    )
                }))
                .children(next.map(|cursor| {
                    design::in_sight(
                        design::calm_button("knowledge-saved-next", "Next page", cx).on_click(
                            cx.listener(move |shell, _, _, cx| {
                                let query = GraphQuery {
                                    before: Some(cursor.clone()),
                                    ..shell.file_index.state.knowledge_browser.query.clone()
                                };
                                shell.browse_file_knowledge(query, true, cx);
                            }),
                        ),
                    )
                })),
        );
    } else if page.truncated {
        column = column.child(parts::quiet(
            "knowledge-saved-more",
            "There is more than fits here. Type a name or a word to find a link.",
            None,
            cx,
        ));
    }
    column.into_any_element()
}

/// Why the list is empty, and what to do about it. A search that finds nothing
/// never says that nothing is saved.
fn nothing(shell: &Shell, page: &GraphPage, cx: &mut Context<Shell>) -> AnyElement {
    let query = &shell.file_index.state.knowledge_browser.query;
    let narrowed = query.relation.is_some() || query.entity_id.is_some();
    let (words, press) = if page.next.is_some() {
        (
            "Nothing on this page matches. Look at the next page, or try other words.".to_owned(),
            None,
        )
    } else if let Some(text) = &query.text {
        (
            format!("No link matches “{text}”."),
            // The line over the list has this press when a kind is chosen as well.
            (!narrowed).then(|| everything(cx).into_any_element()),
        )
    } else if narrowed {
        ("No link of this kind was found.".to_owned(), None)
    } else if shell.file_index.state.roots.is_empty() {
        (
            "There are no links yet. Add a folder, and Sovra notes how the people, places and things in it belong together.".to_owned(),
            Some(
                design::in_sight(
                    design::text_button("knowledge-saved-add-folder", "Add a folder", cx).on_click(
                        cx.listener(|shell, _, window, cx| {
                            shell.open_knowledge(KnowledgePlace::Folders, cx);
                            shell.choose_index_folder(window, cx);
                        }),
                    ),
                )
                .into_any_element(),
            ),
        )
    } else if shell.file_index.state.still_reading() {
        (
            "There are no links yet. Sovra adds them while it reads your folders.".to_owned(),
            None,
        )
    } else {
        (
            "There are no links yet. Sovra adds one when a file says how two things belong together, such as “The party depends on dry weather”.".to_owned(),
            None,
        )
    };
    parts::quiet("knowledge-saved-empty", words, press, cx)
}

/// One link as a sentence, and under it the file it comes from.
fn line(
    index: usize,
    page: &GraphPage,
    link: &GraphRelation,
    here: bool,
    zone: &sovra_core::LocalZone,
    cx: &mut Context<Shell>,
) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let words = sentence(page, link);
    let mut about = Vec::new();
    if let Some(source) = page
        .sources
        .iter()
        .find(|source| link.evidence.contains(&source.id))
    {
        about.push(file_name(&source.path));
    }
    about.push(date(link.basis.recorded_at, zone));
    if link.expired_at.is_some() {
        about.push("replaced since".into());
    }
    if !link.sources_current {
        about.push("the file has changed since".into());
    }
    let about = SharedString::from(about.join(" · "));
    let icon = match &link.subject {
        GraphEndpoint::Entity(id) => page
            .entities
            .iter()
            .find(|one| one.id == *id)
            .map_or(IconName::Link, |one| thing_icon(&one.kind)),
        GraphEndpoint::Source(_) => IconName::FileText,
    };
    let id = link.id.clone();
    design::in_sight(
        design::button(("knowledge-saved-open", index), "", cx)
            .ghost()
            .w_full()
            .h_auto()
            .justify_start()
            .px(t.space.small)
            .py(t.space.snug)
            .when(here, |line| line.bg(t.nav_active_background))
            .toggled(here)
            .accessibility_label(format!("{words}. {about}"))
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .items_center()
                    .gap(t.space.small)
                    .child(crate::artifacts_view::tile::badge(icon, cx))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .items_start()
                            .child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .whitespace_normal()
                                    .line_clamp(3)
                                    .text_left()
                                    .sovra_text(TextRole::Body, cx)
                                    .child(words),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .truncate()
                                    .text_left()
                                    .sovra_text(TextRole::Detail, cx)
                                    .text_color(t.text_secondary)
                                    .child(about),
                            ),
                    ),
            )
            .on_click(cx.listener(move |shell, _, _, cx| {
                shell.file_index.state.knowledge_browser.close_evidence();
                shell.file_index.knowledge.selected = Some(id.clone());
                if !shell.knowledge_map.place.has_room_beside() {
                    shell.back_to_top_of(KnowledgePlace::Map);
                }
                cx.notify();
            })),
    )
}

/// A quiet line that says what goes on, read out when it comes.
pub(crate) fn told(id: &'static str, words: &'static str, cx: &mut Context<Shell>) -> AnyElement {
    let t = design::tokens(cx);
    design::announced(
        div()
            .id(id)
            .test_support()
            .role(Role::Status)
            .aria_label(words),
    )
    .w_full()
    .min_w_0()
    .px(t.space.small)
    .sovra_text(TextRole::Detail, cx)
    .text_color(t.text_secondary)
    .child(words)
    .into_any_element()
}

/// What went wrong, for a person. The one text the state itself writes speaks
/// of things this page never shows.
fn plain_problem(error: &str) -> String {
    if error.starts_with("Folder access or included files changed") {
        "Your folders changed, so the links have to be looked up again.".into()
    } else {
        error.to_owned()
    }
}

/// "Mia works at The Print Room".
fn sentence(page: &GraphPage, link: &GraphRelation) -> String {
    format!(
        "{} {} {}",
        name_of(page, &link.subject),
        joining(&link.relation),
        name_of(page, &link.object)
    )
}

/// What a thing is called, or the name of a file.
fn name_of(page: &GraphPage, end: &GraphEndpoint) -> String {
    match end {
        GraphEndpoint::Entity(id) => page.entities.iter().find(|one| one.id == *id).map_or_else(
            || "something Sovra cannot show".into(),
            |one| one.label.clone(),
        ),
        GraphEndpoint::Source(id) => page
            .sources
            .iter()
            .find(|source| source.id == *id)
            .map_or_else(
                || "a file Sovra cannot show".into(),
                |source| file_name(&source.path),
            ),
    }
}

/// How Sovra knows a link, and whether that still holds.
fn status(link: &GraphRelation) -> String {
    let known = match link.basis.tier {
        EvidenceTier::FilesystemObservation => "Seen in your folders",
        EvidenceTier::DeterministicExtraction => "Read from a file",
        EvidenceTier::HeuristicExtraction => "Worked out from the wording of a file, not checked",
        EvidenceTier::ModelInference => "A helper’s reading, not checked",
        EvidenceTier::UserAssertion => "You said so",
        EvidenceTier::LegacyImport => "Brought over from before, and it is not known from where",
    };
    let mut words = format!("{known}.");
    if link.expired_at.is_some() {
        words.push_str(" It was replaced since.");
    }
    if !link.sources_current {
        words.push_str(" The file has changed since.");
    }
    words
}

/// The day something happened in Sovra (`value` is Unix seconds), on the
/// person's clock.
fn date(value: u64, zone: &sovra_core::LocalZone) -> String {
    i64::try_from(value)
        .ok()
        .filter(|v| time::OffsetDateTime::from_unix_timestamp(*v).is_ok())
        .map_or("an unknown day".into(), |v| {
            zone.day_words(sovra_core::Timestamp(v * 1_000))
        })
}

/// The folder a file lies in, from the one a person added on: "Work › Garden".
/// Two files of one name are told apart by it.
pub(crate) fn folder_of(state: &IndexState, file: &PassageRef, path: &str) -> String {
    let added = state
        .roots
        .iter()
        .find(|root| root.id == file.root_id)
        .map(|root| super::words::folder_name(&root.path));
    let mut inside = path
        .split(['/', '\\'])
        .filter(|part| !part.is_empty())
        .map(str::to_owned)
        .collect::<Vec<_>>();
    // The file itself.
    inside.pop();
    added
        .into_iter()
        .chain(inside)
        .collect::<Vec<_>>()
        .join(" › ")
}

/// A date a file states ("true from 1 March 2024"). It is stored as that
/// day's UTC midnight, so it is read back on UTC to keep the day the file says.
pub(crate) fn stated_date(value: u64) -> String {
    date(value, &sovra_core::LocalZone::utc())
}

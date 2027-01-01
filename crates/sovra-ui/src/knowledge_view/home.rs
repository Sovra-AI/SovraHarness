//! The home page of Knowledge: what waits for a person, then a few lines each
//! of what Sovra knows about them, their folders, the people they know and how
//! things connect. A part with nothing in it keeps its place as one quiet
//! line, so the page does not move when the first thing comes.

use super::*;
use crate::projects_view::parts::{self, Line, State};
use gpui_kit::{AnyElement, Role, SharedString};
use sovra_core::file_index::{IndexStatus, IndexedRoot, live::ScanPicture};
use sovra_core::{
    MemoryAction, MemoryListQuery, MemoryReviewEvent, MemoryStatus, format_relative_time,
};

/// How many details and folders the page shows of its own.
const SHOWN: usize = 3;
/// How many faces.
const PEOPLE_SHOWN: usize = 6;

impl Shell {
    /// Asks for the newest saved details the home page shows.
    pub(super) fn load_newest_details(&mut self, cx: &mut Context<Self>) {
        if self.knowledge.newest.loading {
            return;
        }
        let command = self
            .knowledge
            .newest
            .begin(MemoryAction::List(MemoryListQuery {
                limit: SHOWN,
                ..MemoryListQuery::default()
            }));
        let request_id = command.request_id;
        if let Err(error) = cx
            .global::<RuntimeClient>()
            .0
            .send(Command::Memory(command))
        {
            self.knowledge.newest.apply(&MemoryReviewEvent {
                request_id,
                result: Err(error.to_string()),
            });
        }
        cx.notify();
    }

    /// Takes in what the store answers, and asks again when what is saved has
    /// changed while the home page is on screen.
    pub(crate) fn observe_newest_details(
        &mut self,
        event: &sovra_core::MemoryEvent,
        cx: &mut Context<Self>,
    ) {
        use sovra_core::{MemoryEvent, MemoryJobState, MemoryReviewResult};
        let changed = match event {
            MemoryEvent::Review(event) => {
                if self.knowledge.newest.apply(event) {
                    cx.notify();
                    return;
                }
                matches!(
                    event.result,
                    Ok(MemoryReviewResult::Changed(_) | MemoryReviewResult::SourceStopped(_))
                )
            }
            MemoryEvent::Processed(job) => {
                job.state == MemoryJobState::Complete && !job.fact_ids.is_empty()
            }
            _ => false,
        };
        if changed
            && self.state.active_tab == sovra_core::NavTab::Knowledge
            && self.knowledge.shows(KnowledgePlace::Home)
        {
            self.load_newest_details(cx);
        }
    }

    /// How many things wait for a person's yes or no.
    fn waiting_for_you(&self) -> usize {
        self.file_index.state.knowledge_pending.len() + usize::from(self.pattern_offer.is_some())
    }
}

pub(super) fn render(shell: &Shell, cx: &mut Context<Shell>) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    if crate::knowledge_explorer::searching(shell, cx) {
        return crate::knowledge_explorer::results(shell, cx).into_any_element();
    }
    v_flex()
        .id("knowledge-home")
        .test_support()
        .w_full()
        .min_w_0()
        .gap(t.space.large)
        .children(crate::knowledge_explorer::options_panel(shell, cx))
        .children(waiting(shell, cx))
        .child(about_you(shell, cx))
        .child(folders(shell, cx))
        .child(people(shell, cx))
        .child(map(shell, cx))
        .into_any_element()
}

/// One line with one press, and only while something waits.
fn waiting(shell: &Shell, cx: &mut Context<Shell>) -> Option<AnyElement> {
    let count = shell.waiting_for_you();
    if count == 0 {
        return None;
    }
    let t = design::tokens(cx);
    let words = if count == 1 {
        "Sovra found something and needs your yes or no.".to_owned()
    } else {
        format!("Sovra found {count} things and needs your yes or no.")
    };
    Some(
        h_flex()
            .id("knowledge-waiting")
            .test_support()
            .w_full()
            .min_w_0()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(t.space.small)
            .p(t.space.small)
            .rounded(t.radius.card)
            .bg(t.board.accent_soft)
            .child(
                div()
                    .id("knowledge-waiting-text")
                    .test_support()
                    .role(Role::Note)
                    .aria_label(words.clone())
                    .min_w_0()
                    .whitespace_normal()
                    .sovra_text(TextRole::Body, cx)
                    .child(design::paragraph(words)),
            )
            .child(design::in_sight(
                design::calm_button("knowledge-waiting-open", "Have a look", cx).on_click(
                    cx.listener(|shell, _, _, cx| {
                        shell.open_knowledge(KnowledgePlace::Waiting, cx);
                    }),
                ),
            ))
            .into_any_element(),
    )
}

/// What a person is asked to decide, on a page of its own.
pub(super) fn waiting_page(shell: &Shell, cx: &mut Context<Shell>) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let offer = shell.pattern_offer.is_some();
    v_flex()
        .id("knowledge-waiting-page")
        .test_support()
        .w_full()
        .min_w_0()
        .gap(t.space.large)
        .child(crate::knowledge_review::render(&shell.file_index.state, cx))
        .when(offer, |page| page.child(patterns::offer(shell, cx)))
        .when(shell.waiting_for_you() == 0, |page| {
            page.child(parts::quiet(
                "knowledge-waiting-none",
                "Nothing is waiting for you.",
                None,
                cx,
            ))
        })
}

fn see_all(
    id: &'static str,
    place: KnowledgePlace,
    count: Option<usize>,
    what: &str,
    cx: &mut Context<Shell>,
) -> AnyElement {
    design::in_sight(
        parts::see_all(id, count, what, cx)
            .on_click(cx.listener(move |shell, _, _, cx| shell.open_knowledge(place, cx))),
    )
    .into_any_element()
}

fn about_you(shell: &Shell, cx: &mut Context<Shell>) -> AnyElement {
    let newest = &shell.knowledge.newest;
    let facts = &newest.page.facts;
    let count = newest
        .page
        .overview
        .as_ref()
        .map(|overview| overview.current);
    let part = parts::part(
        "knowledge-home-about",
        "knowledge-home-about-title",
        KnowledgePlace::AboutYou.title(),
        Some(see_all(
            "knowledge-memories",
            KnowledgePlace::AboutYou,
            count,
            "details about you",
            cx,
        )),
        cx,
    );
    if let Some(error) = &newest.error {
        return part
            .child(parts::problem(
                "knowledge-home-about-problem",
                error.clone(),
                Some(
                    design::text_button("knowledge-home-about-retry", "Try again", cx)
                        .on_click(cx.listener(|shell, _, _, cx| shell.load_newest_details(cx)))
                        .into_any_element(),
                ),
                cx,
            ))
            .into_any_element();
    }
    if facts.is_empty() {
        let words = if newest.loading {
            "Looking at what is saved…"
        } else {
            match shell.workspace().memory_status {
                MemoryStatus::Paused => {
                    "Nothing yet, and Sovra notes nothing while remembering is off. You can still tell it something yourself."
                }
                MemoryStatus::WaitingForModel => {
                    "Nothing yet. Sovra notes useful details as you chat once you have chosen an AI. You can also tell it something now."
                }
                MemoryStatus::Loading
                | MemoryStatus::Unavailable
                | MemoryStatus::Ready
                | MemoryStatus::Working
                | MemoryStatus::Failed(_) => {
                    "Nothing yet. Sovra notes useful details as you chat, or you can tell it something now."
                }
            }
        };
        let tell = (!newest.loading).then(|| {
            design::text_button("knowledge-tell-something", "Tell Sovra something", cx)
                .on_click(
                    cx.listener(|shell, _, window, cx| shell.tell_sovra_something(window, cx)),
                )
                .into_any_element()
        });
        return part
            .child(parts::quiet("knowledge-home-about-none", words, tell, cx))
            .into_any_element();
    }
    let now = crate::shell::wall_time();
    part.children(facts.iter().take(SHOWN).enumerate().map(|(index, fact)| {
        let id = fact.id.clone();
        let when = format_relative_time(fact.created_at, now);
        parts::row(cx).child(design::in_sight(
            parts::short(
                ("knowledge-newest", index),
                format!("{}. Saved {when}", fact.content),
                Line {
                    icon: IconName::Brain,
                    state: State::Fine,
                    name: one_line(&fact.content),
                    detail: when.into(),
                    told: None,
                },
                false,
                cx,
            )
            .on_click(cx.listener(move |shell, _, _, cx| {
                let id = id.clone();
                shell.open_knowledge(KnowledgePlace::AboutYou, cx);
                shell.memory_view.update(cx, |view, cx| view.see(id, cx));
            })),
        ))
    }))
    .into_any_element()
}

/// A detail in a person's words can run over lines; in a list it takes one.
fn one_line(words: &str) -> SharedString {
    words
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .into()
}

fn folders(shell: &Shell, cx: &mut Context<Shell>) -> AnyElement {
    let roots = &shell.file_index.state.roots;
    let part = parts::part(
        "knowledge-home-folders",
        "knowledge-home-folders-title",
        KnowledgePlace::Folders.title(),
        Some(see_all(
            "knowledge-files",
            KnowledgePlace::Folders,
            Some(roots.len()),
            "folders",
            cx,
        )),
        cx,
    );
    if roots.is_empty() {
        let add = design::text_button("knowledge-add-first-folder", "Add a folder", cx)
            .on_click(cx.listener(|shell, _, window, cx| {
                shell.open_knowledge(KnowledgePlace::Folders, cx);
                shell.choose_index_folder(window, cx);
            }))
            .into_any_element();
        return part
            .child(parts::quiet(
                "knowledge-home-folders-none",
                "Sovra has not read a folder yet. Choose one, and you can ask about what is in it.",
                Some(add),
                cx,
            ))
            .into_any_element();
    }
    part.children(first_to_look_at(roots).into_iter().map(|(index, root)| {
        let (name, detail, state) = folder_words(root);
        let id = root.id.clone();
        parts::row(cx).child(design::in_sight(
            parts::short(
                ("knowledge-folder", index),
                format!("{name}. {detail}"),
                Line {
                    icon: IconName::Folder,
                    state,
                    name: name.into(),
                    detail: detail.into(),
                    told: None,
                },
                false,
                cx,
            )
            .on_click(cx.listener(move |shell, _, window, cx| {
                shell.browse_index_folder(Some(id.clone()), window, cx);
            })),
        ))
    }))
    .into_any_element()
}

/// The folders the page has room for: what needs a person first, then what is
/// being read, then the rest as they stand. Each keeps its own number.
fn first_to_look_at(roots: &[IndexedRoot]) -> Vec<(usize, &IndexedRoot)> {
    let mut roots: Vec<_> = roots.iter().enumerate().collect();
    roots.sort_by_key(|(_, root)| match root.status {
        IndexStatus::Failed | IndexStatus::Interrupted | IndexStatus::Cancelled => 0,
        IndexStatus::Scanning | IndexStatus::Pending => 1,
        IndexStatus::Ready => 2,
    });
    roots.truncate(SHOWN);
    roots
}

/// A folder's own name, how far reading it has come, and whether that needs
/// the person's eye.
fn folder_words(root: &IndexedRoot) -> (String, String, State) {
    let name = root.path.file_name().map_or_else(
        || root.path.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    );
    let (detail, state) = match root.status {
        IndexStatus::Scanning => (
            ScanPicture::of(&root.progress).count_line.clone(),
            State::Fine,
        ),
        IndexStatus::Pending if root.auto_refresh => ("Waiting to be read".to_owned(), State::Fine),
        IndexStatus::Pending => ("Paused".to_owned(), State::Fine),
        IndexStatus::Ready => ("Read".to_owned(), State::Fine),
        IndexStatus::Cancelled | IndexStatus::Interrupted => {
            ("Reading stopped".to_owned(), State::Failed)
        }
        IndexStatus::Failed => ("Could not be read".to_owned(), State::Failed),
    };
    (name, detail, state)
}

fn people(shell: &Shell, cx: &mut Context<Shell>) -> AnyElement {
    let t = design::tokens(cx);
    let everyone = &shell.workspace().connections.people.people;
    let part = parts::part(
        "knowledge-home-people",
        "knowledge-home-people-title",
        KnowledgePlace::People.title(),
        Some(see_all(
            "knowledge-people",
            KnowledgePlace::People,
            Some(everyone.len()),
            "people",
            cx,
        )),
        cx,
    );
    if everyone.is_empty() {
        return part
            .child(parts::quiet(
                "knowledge-home-people-none",
                "Nobody yet. People come in when you connect WhatsApp.",
                Some(
                    design::text_button("knowledge-connect-people", "Open Connections", cx)
                        .on_click(cx.listener(|shell, _, _, cx| {
                            shell.select_tab(sovra_core::NavTab::Connections, cx);
                        }))
                        .into_any_element(),
                ),
                cx,
            ))
            .into_any_element();
    }
    part.child(
        h_flex()
            .w_full()
            .min_w_0()
            .flex_wrap()
            .gap(t.space.small)
            .children(
                everyone
                    .iter()
                    .take(PEOPLE_SHOWN)
                    .enumerate()
                    .map(|(index, person)| {
                        let id = person.id.clone();
                        design::in_sight(people::face(index, person, cx).on_click(cx.listener(
                            move |shell, _, _, cx| {
                                shell.open_knowledge(KnowledgePlace::People, cx);
                                shell.people_selected = Some(id.clone());
                            },
                        )))
                    }),
            ),
    )
    .into_any_element()
}

fn map(shell: &Shell, cx: &mut Context<Shell>) -> AnyElement {
    let links = discoveries::links(shell);
    let detail = match links {
        Some(1) => "1 link".to_owned(),
        Some(count) if count > 1 => {
            format!(
                "{} links",
                sovra_core::file_index::ontology::group_digits(count)
            )
        }
        _ => String::new(),
    };
    let spoken = if detail.is_empty() {
        "See how things connect".to_owned()
    } else {
        format!("See how things connect. {detail}")
    };
    parts::part(
        "knowledge-home-map",
        "knowledge-home-map-title",
        KnowledgePlace::Map.title(),
        Some(see_all(
            "knowledge-relationships",
            KnowledgePlace::Map,
            None,
            "links between things",
            cx,
        )),
        cx,
    )
    .child(
        parts::row(cx).child(design::in_sight(
            parts::short(
                "knowledge-open-map",
                spoken,
                Line {
                    icon: IconName::Workflow,
                    state: State::Fine,
                    name: "How things connect".into(),
                    detail: detail.into(),
                    told: None,
                },
                false,
                cx,
            )
            .on_click(cx.listener(|shell, _, _, cx| shell.open_knowledge_map(cx))),
        )),
    )
    .into_any_element()
}

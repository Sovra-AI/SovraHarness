//! The page of results: what was found, the best match first and the rest under
//! the group it belongs to, and what to do when there is nothing.

use super::*;
use parts::{Line, State};
use sovra_core::file_index::semantic;

/// How many of a group show before all of it is asked for.
const SHOWN: usize = 3;

/// The group's own parts of the page.
struct GroupIds {
    part: &'static str,
    title: &'static str,
    all: &'static str,
    /// What "See all" is said to show.
    what: &'static str,
}

const fn ids(group: FoundGroup) -> GroupIds {
    let (part, title, all, what) = match group {
        FoundGroup::AboutYou => (
            "explore-about-you",
            "explore-about-you-title",
            "explore-about-you-all",
            "details about you",
        ),
        FoundGroup::Files => (
            "explore-files",
            "explore-files-title",
            "explore-files-all",
            "files",
        ),
        FoundGroup::People => (
            "explore-people",
            "explore-people-title",
            "explore-people-all",
            "people",
        ),
        FoundGroup::Projects => (
            "explore-projects",
            "explore-projects-title",
            "explore-projects-all",
            "places in projects",
        ),
        FoundGroup::SavedWork => (
            "explore-saved-work",
            "explore-saved-work-title",
            "explore-saved-work-all",
            "places in saved work",
        ),
    };
    GroupIds {
        part,
        title,
        all,
        what,
    }
}

const fn icon(group: FoundGroup) -> IconName {
    match group {
        FoundGroup::AboutYou => IconName::Brain,
        FoundGroup::Files => IconName::FileText,
        FoundGroup::People => IconName::User,
        FoundGroup::Projects => IconName::Folder,
        FoundGroup::SavedWork => IconName::LibraryBig,
    }
}

fn things(count: usize) -> String {
    match count {
        0 => "Nothing found".to_owned(),
        1 => "1 thing found".to_owned(),
        count => format!("{count} things found"),
    }
}

/// Wording as one line of a list shows it. Where the words that were asked for
/// stand further down, [`Found::words`] starts there already.
fn in_short(words: &str) -> String {
    const LONG: usize = 160;
    let line = words.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut shown: String = line.chars().take(LONG).collect();
    if shown.len() < line.len() {
        shown.push('…');
    }
    shown
}

/// The quieter line under a result: where it is, and the wording that matches.
/// Under the heading of its own group the group is not said again.
fn second_line(one: &Found, under_heading: bool) -> String {
    let words = in_short(&one.words);
    let place = (!under_heading || one.place != one.group.title()).then_some(one.place.as_str());
    // A detail is its own wording, and needs no second telling of it.
    let words = (!words.is_empty() && words != in_short(&one.title)).then(|| {
        if one.group == FoundGroup::People {
            words
        } else {
            format!("“{words}”")
        }
    });
    match (place, words) {
        (Some(place), Some(words)) => format!("{place} · {words}"),
        (Some(place), None) => place.to_owned(),
        (None, Some(words)) => words,
        (None, None) => String::new(),
    }
}

/// What a source had to say about itself, in the names the page uses.
pub(super) fn notice(note: &str) -> String {
    let told = |place: &str, rest: &str| format!("{place}: {rest}");
    if let Some(rest) = note.strip_prefix("Folders · ") {
        told("Your folders", rest)
    } else if let Some(rest) = note.strip_prefix("About you · ") {
        told("About you", rest)
    } else if let Some(rest) = note.strip_prefix("Artifacts · ") {
        told("Saved work", rest)
    } else {
        note.to_owned()
    }
}

/// What was found, and how it was searched for.
pub(crate) fn results(shell: &Shell, cx: &mut Context<Shell>) -> impl IntoElement + use<> {
    let view = &shell.explorer;
    let t = design::tokens(cx);
    let column = v_flex()
        .id("knowledge-results")
        .test_support()
        .role(Role::Group)
        .aria_label("Search results")
        .relative()
        .w_full()
        .min_w_0()
        .gap(t.space.medium)
        .child(design::width_probe(cx, |shell: &mut Shell| {
            &mut shell.explorer.room
        }))
        .on_key_down(
            cx.listener(|shell, event: &gpui_kit::KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" && shell.close_in_search(window, cx) {
                    cx.stop_propagation();
                }
            }),
        )
        .children(options_panel(shell, cx))
        .children(under_way(shell, cx))
        .children(problem(shell, cx))
        .child(how_many(shell, cx))
        .children(has_changed(shell, cx))
        .children(options::rules_left_out(shell, cx));
    let Some(shown) = &view.shown else {
        return column;
    };
    if shown.found.is_empty() {
        return column
            .child(nothing(shell, shown, cx))
            .children(notices(shell, &shown.report, cx));
    }
    column
        .child(filters(view, shown, cx))
        .child(found(shell, shown, cx))
        .children(notices(shell, &shown.report, cx))
        .children(map::section(shell, shown, cx))
}

/// One quiet line while more may still turn up. It is gone once all is read.
fn under_way(shell: &Shell, cx: &App) -> Option<AnyElement> {
    let state = &shell.file_index.state;
    let (id, words) = if let Some(words) = knowledge_search::still_reading(state) {
        ("knowledge-folder-status", words)
    } else {
        (
            "knowledge-meaning-status",
            knowledge_search::meaning_gets_ready(state)?,
        )
    };
    let t = design::tokens(cx);
    Some(
        div()
            .id(id)
            .test_support()
            .role(Role::Status)
            .aria_label(words.clone())
            .w_full()
            .min_w_0()
            .px(t.space.small)
            .whitespace_normal()
            .sovra_text(TextRole::Detail, cx)
            .text_color(t.text_secondary)
            .child(design::paragraph(words))
            .into_any_element(),
    )
}

fn problem(shell: &Shell, cx: &mut Context<Shell>) -> Option<AnyElement> {
    let words = shell.explorer.problem.clone()?;
    let again = design::in_sight(
        design::text_button("explore-retry", "Try again", cx)
            .on_click(cx.listener(|shell, _, _, cx| shell.explore_sources(cx))),
    );
    Some(parts::problem(
        "explore-problem",
        words,
        Some(again.into_any_element()),
        cx,
    ))
}

/// How many things were found, said once for each search, and beside it that
/// newer results are on their way.
fn how_many(shell: &Shell, cx: &mut Context<Shell>) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let view = &shell.explorer;
    let words = view.words(cx);
    let (seen, told) = match &view.shown {
        Some(shown) => {
            let count = things(shown.found.len());
            let told = format!("{count} for “{}”", shown.words);
            (
                if shown.found.is_empty() {
                    told.clone()
                } else {
                    count
                },
                told,
            )
        }
        None if view.problem.is_some() => (String::new(), String::new()),
        None => {
            let words = "Searching everything Sovra knows…".to_owned();
            (words.clone(), words)
        }
    };
    let renewing = view.shown.as_ref().is_some_and(|shown| {
        view.pending.is_some() || (view.problem.is_none() && shown.words != words)
    });
    h_flex()
        .w_full()
        .min_w_0()
        .flex_wrap()
        .items_center()
        .gap(t.space.small)
        .px(t.space.small)
        .when(!told.is_empty(), |line| {
            line.child(
                design::announced(
                    div()
                        .id("explore-status")
                        .test_support()
                        .role(Role::Status)
                        .aria_label(told),
                )
                .min_w_0()
                .whitespace_normal()
                .sovra_text(TextRole::Detail, cx)
                .text_color(t.text_secondary)
                .child(seen),
            )
        })
        .when(renewing, |line| {
            line.child(
                div()
                    .id("explore-renewing")
                    .test_support()
                    .role(Role::Note)
                    .aria_label("Looking again…")
                    .flex_shrink_0()
                    .sovra_text(TextRole::Detail, cx)
                    .text_color(t.text_secondary)
                    .child("Looking again…"),
            )
        })
}

fn has_changed(shell: &Shell, cx: &mut Context<Shell>) -> Option<AnyElement> {
    let view = &shell.explorer;
    if !view.changed || view.shown.is_none() || view.pending.is_some() {
        return None;
    }
    let again = design::in_sight(
        design::text_button("explore-again", "Search again", cx)
            .on_click(cx.listener(|shell, _, _, cx| shell.explore_sources(cx))),
    );
    Some(parts::quiet(
        "explore-changed",
        "Something has changed since this search.",
        Some(again.into_any_element()),
        cx,
    ))
}

/// Nothing was found: where Sovra looked, and what may help.
fn nothing(shell: &Shell, shown: &Shown, cx: &mut Context<Shell>) -> impl IntoElement + use<> {
    use sovra_core::MemoryStatus;
    let t = design::tokens(cx);
    let folders = !shell.file_index.state.roots.is_empty();
    let without_you = match shell.workspace().memory_status {
        MemoryStatus::Paused => {
            Some(" Remembering is off, so it did not look in what it knows about you.")
        }
        MemoryStatus::Unavailable => Some(
            " It could not look in what it knows about you: that cannot be read at the moment.",
        ),
        MemoryStatus::Loading
        | MemoryStatus::WaitingForModel
        | MemoryStatus::Ready
        | MemoryStatus::Working
        | MemoryStatus::Failed(_) => None,
    };
    let looked = format!(
        "Sovra looked in {}{} people, projects and saved work.{}{}",
        if without_you.is_none() {
            "what it knows about you, "
        } else {
            ""
        },
        if folders { "your folders," } else { "your" },
        without_you.unwrap_or_default(),
        if folders {
            ""
        } else {
            " It has not read a folder yet."
        },
    );
    let help = if shown.words.split_whitespace().count() > 1 {
        "Try fewer words, or another word for the same thing. If it is in a file, add the folder that file is in."
    } else {
        "Try another word for the same thing. If it is in a file, add the folder that file is in."
    };
    v_flex()
        .id("explore-nothing")
        .test_support()
        .w_full()
        .min_w_0()
        .items_start()
        .gap(t.space.small)
        .px(t.space.small)
        .child(parts::caption("explore-nothing-where", looked, cx))
        .child(parts::caption("explore-nothing-help", help, cx))
        .child(design::in_sight(
            design::calm_button("explore-add-folder", "Add a folder", cx)
                .icon(IconName::FolderOpen)
                .on_click(cx.listener(|shell, _, window, cx| {
                    shell.open_knowledge(KnowledgePlace::Folders, cx);
                    shell.choose_index_folder(window, cx);
                })),
        ))
}

/// What a source could not say, such as a folder that is not read to the end.
fn notices(shell: &Shell, report: &Exploration, cx: &App) -> Option<AnyElement> {
    // Without a folder there is nothing to say about how files were searched.
    let folders = !shell.file_index.state.roots.is_empty();
    let mut notes = Vec::new();
    for note in &report.notices {
        let Some(told) = semantic::for_person(note) else {
            continue;
        };
        let about_files = told != *note;
        if map::is_about_links(note) || (about_files && !folders) || notes.contains(&told) {
            continue;
        }
        notes.push(told);
    }
    if notes.is_empty() {
        return None;
    }
    let t = design::tokens(cx);
    Some(
        v_flex()
            .w_full()
            .min_w_0()
            .gap(t.space.compact)
            .px(t.space.small)
            .children(notes.into_iter().enumerate().map(|(i, note)| {
                let words = notice(&note);
                div()
                    .id(("explore-summary", i))
                    .test_support()
                    .role(Role::Note)
                    .aria_label(words.clone())
                    .w_full()
                    .min_w_0()
                    .whitespace_normal()
                    .sovra_text(TextRole::Detail, cx)
                    .text_color(t.text_secondary)
                    .child(design::paragraph(words))
            }))
            .into_any_element(),
    )
}

/// Everything, or one group of it. A group with nothing in it cannot be chosen.
fn filters(
    view: &ExplorerView,
    shown: &Shown,
    cx: &mut Context<Shell>,
) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let kept = view.kept_to();
    let choices = std::iter::once(None).chain(FoundGroup::ALL.into_iter().map(Some));
    h_flex()
        .id("explore-filters")
        .test_support()
        .role(Role::Group)
        .aria_label("What to show")
        .w_full()
        .min_w_0()
        .flex_wrap()
        .gap(t.space.compact)
        .children(choices.enumerate().map(|(i, group)| {
            let name = group.map_or("Everything", FoundGroup::title);
            let count = shown
                .found
                .iter()
                .filter(|one| group.is_none_or(|group| one.group == group))
                .count();
            let label = if count == 0 {
                name.to_owned()
            } else {
                format!("{name} {count}")
            };
            design::in_sight(
                design::library::tab(("explore-filter", i), label, kept == group, cx)
                    .accessibility_label(if count == 0 {
                        format!("{name}, nothing found")
                    } else {
                        format!("{name}, {count} found")
                    })
                    .disabled(count == 0)
                    .on_click(cx.listener(move |shell, _, _, cx| shell.keep_to(group, cx))),
            )
        }))
}

/// The list, and beside it what is open where there is room for both.
fn found(shell: &Shell, shown: &Shown, cx: &mut Context<Shell>) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let view = &shell.explorer;
    let beside = view.room.fits_detail_pane();
    let list = list(shell, shown, beside, cx);
    let open = view
        .opened
        .filter(|_| beside)
        .and_then(|place| Some((place, shown.found.get(place)?)))
        .map(|(place, one)| {
            div()
                .id("explore-beside")
                .test_support()
                .w(t.layout.detail_width)
                .flex_shrink_0()
                .mt(view.beside_from)
                .sovra_surface(Surface::Matte, cx)
                .p(t.space.medium)
                .child(opened::render(shell, shown, place, one, cx))
        });
    h_flex()
        .relative()
        .w_full()
        .min_w_0()
        .items_start()
        .gap(t.space.large)
        .child(view.list_at.probe())
        .child(list)
        .children(open)
}

fn list(
    shell: &Shell,
    shown: &Shown,
    beside: bool,
    cx: &mut Context<Shell>,
) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let view = &shell.explorer;
    let mut groups: Vec<AnyElement> = Vec::new();
    if let Some(group) = view.kept_to() {
        let all: Vec<_> = of(shown, group).collect();
        let ids = ids(group);
        groups.push(
            parts::part(ids.part, ids.title, group.title(), None, cx)
                .children(
                    all.into_iter()
                        .map(|(place, one)| line(shell, shown, (place, one), true, beside, cx)),
                )
                .into_any_element(),
        );
    } else {
        if let Some(best) = shown.found.first() {
            groups.push(
                parts::part("explore-best", "explore-best-title", "Best match", None, cx)
                    .child(line(shell, shown, (0, best), false, beside, cx))
                    .into_any_element(),
            );
        }
        for group in FoundGroup::ALL {
            // The best match stands over the groups and is not told twice.
            let rest: Vec<_> = of(shown, group).filter(|(place, _)| *place != 0).collect();
            if rest.is_empty() {
                continue;
            }
            let ids = ids(group);
            let more = (rest.len() > SHOWN).then(|| {
                design::in_sight(
                    parts::see_all(ids.all, Some(of(shown, group).count()), ids.what, cx).on_click(
                        cx.listener(move |shell, _, _, cx| {
                            shell.keep_to(Some(group), cx);
                        }),
                    ),
                )
                .into_any_element()
            });
            groups.push(
                parts::part(ids.part, ids.title, group.title(), more, cx)
                    .children(
                        rest.into_iter()
                            .take(SHOWN)
                            .map(|found| line(shell, shown, found, true, beside, cx)),
                    )
                    .into_any_element(),
            );
        }
    }
    v_flex()
        .id("explore-list-of-results")
        .test_support()
        .role(Role::Group)
        .aria_label("What was found")
        // No stop for Tab itself: the next one after it is the first line.
        .track_focus(&view.list_focus)
        .tab_stop(false)
        .flex_1()
        .min_w_0()
        .gap(t.space.medium)
        .on_key_down(
            cx.listener(|shell, event: &gpui_kit::KeyDownEvent, window, cx| {
                if event.keystroke.modifiers.modified() {
                    return;
                }
                match event.keystroke.key.as_str() {
                    "down" => window.focus_next(cx),
                    "up" => shell.up_in_results(window, cx),
                    _ => return,
                }
                cx.stop_propagation();
            }),
        )
        .children(groups)
}

/// What was found in one group, each with its place in the whole list.
fn of(shown: &Shown, group: FoundGroup) -> impl Iterator<Item = (usize, &Found)> {
    shown
        .found
        .iter()
        .enumerate()
        .filter(move |(_, one)| one.group == group)
}

/// One result, and under it what is in it when it is open and nothing stands
/// beside the list.
fn line(
    shell: &Shell,
    shown: &Shown,
    (place, one): (usize, &Found),
    under_heading: bool,
    beside: bool,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let t = design::tokens(cx);
    let view = &shell.explorer;
    let open = view.opened == Some(place);
    let detail = second_line(one, under_heading);
    let spoken = if detail.is_empty() {
        one.title.clone()
    } else {
        format!("{}. {detail}", one.title)
    };
    let press = parts::line(
        ("explore-source", place),
        spoken,
        Line {
            icon: icon(one.group),
            state: State::Fine,
            name: one.title.clone().into(),
            detail: detail.into(),
            told: None,
        },
        open,
        cx,
    )
    .toggled(open)
    .on_click(cx.listener(move |shell, _, _, cx| shell.open_found(place, cx)));
    let inside = (open && !beside).then(|| {
        div()
            .id(("explore-inside", place))
            .test_support()
            .w_full()
            .min_w_0()
            .sovra_surface(Surface::Matte, cx)
            .p(t.space.medium)
            .mb(t.space.small)
            .child(opened::render(shell, shown, place, one, cx))
    });
    v_flex()
        .relative()
        .w_full()
        .min_w_0()
        .gap(t.space.hair)
        .child(parts::row(cx).child(design::in_sight(press)))
        .children(inside)
        .when(open && view.bring.get(), |block| {
            block.child(opened::brings_into_sight(shell))
        })
        .into_any_element()
}

impl Shell {
    fn keep_to(&mut self, group: Option<FoundGroup>, cx: &mut Context<Self>) {
        let view = &mut self.explorer;
        view.filter = group;
        view.beside_from = Pixels::ZERO;
        // What is open and not in the list any more would stand there alone.
        if let (Some(group), Some(place), Some(shown)) = (group, view.opened, &view.shown)
            && shown.found.get(place).is_none_or(|one| one.group != group)
        {
            view.opened = None;
        }
        cx.notify();
    }

    /// The keyboard goes one line up, and from the first one to the search box.
    fn up_in_results(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(now) = window.focused(cx) else {
            return;
        };
        self.explorer.list_focus.focus(window, cx);
        window.focus_next(cx);
        if window.focused(cx).as_ref() == Some(&now) {
            self.explorer
                .query
                .update(cx, |query, cx| query.focus(window, cx));
        } else {
            now.focus(window, cx);
            window.focus_prev(cx);
        }
    }
}

#[cfg(test)]
mod words {
    use super::*;

    fn one(group: FoundGroup, title: &str, place: &str, words: &str) -> Found {
        Found {
            group,
            title: title.into(),
            place: place.into(),
            words: words.into(),
            at: FoundAt::Project("p".into()),
            reading: None,
        }
    }

    #[test]
    fn a_result_says_where_it_is_and_what_matches_but_nothing_twice() {
        let file = one(
            FoundGroup::Files,
            "train.pdf",
            "trips/2026",
            "The receipt\nis 40 euros",
        );
        assert_eq!(
            second_line(&file, true),
            "trips/2026 · “The receipt is 40 euros”"
        );
        let top = one(FoundGroup::Files, "a.txt", "Files", "milk");
        assert_eq!(second_line(&top, true), "“milk”", "its heading says Files");
        assert_eq!(second_line(&top, false), "Files · “milk”");
        let detail = one(
            FoundGroup::AboutYou,
            "Mia's birthday is 4 May",
            "About you",
            "Mia's birthday is 4 May",
        );
        assert_eq!(second_line(&detail, false), "About you");
        assert_eq!(second_line(&detail, true), "");
        let person = one(FoundGroup::People, "Mia", "People", "WhatsApp +44 0");
        assert_eq!(second_line(&person, true), "WhatsApp +44 0");
    }

    #[test]
    fn long_wording_is_shortened_between_letters() {
        let short = in_short(&"茶 ".repeat(300));
        assert_eq!(short.chars().count(), 161);
        assert!(short.ends_with('…'));
    }

    #[test]
    fn what_a_source_says_carries_the_name_it_has_on_the_page() {
        assert_eq!(
            notice("Artifacts · The library is locked."),
            "Saved work: The library is locked."
        );
        assert_eq!(notice("Recipes: not read."), "Recipes: not read.");
    }
}

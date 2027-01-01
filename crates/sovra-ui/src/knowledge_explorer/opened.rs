//! One result, opened: where it comes from in plain words, what it says, and the
//! press that goes to the place itself.

use super::*;
use sovra_core::{LocalZone, Timestamp, knowledge_analysis::Excerpt};

/// Of wording longer than this the part that matches shows first. All of it is
/// one press away: a whole file would push the rest of the page out of reach.
const LONG: usize = 4_000;

pub(super) fn render(
    shell: &Shell,
    shown: &Shown,
    place: usize,
    one: &Found,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let t = design::tokens(cx);
    let view = &shell.explorer;
    let excerpt = one
        .reading
        .and_then(|reading| shown.report.readings.get(reading))
        .map(|reading| &reading.excerpt);
    let from = comes_from(
        excerpt,
        &shell.workspace().local_zone_or_utc(),
        crate::shell::wall_time(),
    );
    let from = div()
        .id(("explore-source-provenance", place))
        .test_support()
        .role(Role::Note)
        .aria_label(from.clone())
        .w_full()
        .min_w_0()
        .whitespace_normal()
        .sovra_text(TextRole::Detail, cx)
        .text_color(t.text_secondary)
        .child(design::paragraph(from));
    let close = design::in_sight(
        design::quiet_icon_button("explore-close", IconName::Close, "Close details", cx)
            .flex_shrink_0()
            .on_click(cx.listener(|shell, _, _, cx| {
                shell.explorer.opened = None;
                shell.explorer.whole = false;
                cx.notify();
            })),
    );
    let head = h_flex().w_full().min_w_0().items_start().gap(t.space.small);
    let inside = v_flex()
        .id(("explore-opened", place))
        .test_support()
        .role(Role::Group)
        .aria_label(one.title.clone())
        .w_full()
        .min_w_0()
        .items_start()
        .gap(t.space.small);
    let inside = if view.room.fits_detail_pane() {
        let title = div()
            .id(("explore-source-title", place))
            .test_support()
            .role(Role::Heading)
            .aria_label(one.title.clone())
            .flex_1()
            .min_w_0()
            .whitespace_normal()
            .sovra_text(TextRole::Title, cx)
            .child(design::paragraph(one.title.clone()));
        inside.child(head.child(title).child(close)).child(from)
    } else {
        // Under its own line the title has just been read.
        inside.child(
            head.child(div().flex_1().min_w_0().child(from))
                .child(close),
        )
    };
    let wording = excerpt.map_or(one.words.as_str(), |excerpt| excerpt.wording.as_str());
    let long = wording.chars().nth(LONG).is_some();
    let read = if long && !view.whole {
        one.words.clone()
    } else {
        wording.to_owned()
    };
    inside
        .child(
            div()
                .id(("explore-source-wording", place))
                .test_support()
                .role(Role::Note)
                .aria_label(read.clone())
                .w_full()
                .min_w_0()
                .whitespace_normal()
                .sovra_text(TextRole::Body, cx)
                .child(design::paragraph(read)),
        )
        .when(long, |inside| {
            inside.child(design::in_sight(
                design::text_button(
                    "explore-whole",
                    if view.whole {
                        "Show only the part that matches"
                    } else {
                        "Show all of it"
                    },
                    cx,
                )
                .toggled(view.whole)
                .on_click(cx.listener(|shell, _, _, cx| {
                    shell.explorer.whole = !shell.explorer.whole;
                    cx.notify();
                })),
            ))
        })
        .child(goes_there(place, one, cx))
        .into_any_element()
}

/// The press that leaves for where the thing itself is. What was found is still
/// there on the way back.
pub(super) fn goes_there(place: usize, one: &Found, cx: &mut Context<Shell>) -> AnyElement {
    let button = match &one.at {
        FoundAt::Record(id) => {
            let id = id.clone();
            design::calm_button(("explore-record", place), "Open the original record", cx).on_click(
                cx.listener(move |shell, _, _, cx| {
                    shell.open_memory_source(
                        sovra_core::MemoryAction::InspectSource(id.clone()),
                        cx,
                    );
                    shell.explorer.reading_personal_source = true;
                }),
            )
        }
        FoundAt::Project(id) => {
            let id = id.clone();
            design::calm_button(("explore-project", place), "Open project", cx)
                .on_click(cx.listener(move |shell, _, _, cx| shell.open_project(&id, cx)))
        }
        FoundAt::SavedWork { id, .. } => {
            let id = id.clone();
            design::calm_button(("explore-artifact", place), "Open saved work", cx)
                .on_click(cx.listener(move |shell, _, _, cx| shell.open_artifact(&id, cx)))
        }
        FoundAt::File(reference) => {
            let (root, name) = (reference.root_id.clone(), one.title.clone());
            design::calm_button(("explore-folder", place), "Open its folder", cx).on_click(
                cx.listener(move |shell, _, window, cx| {
                    shell.browse_index_file(root.clone(), &name, window, cx);
                }),
            )
        }
        FoundAt::Person(id) => {
            let id = id.clone();
            design::calm_button(("explore-person", place), "Open in People", cx).on_click(
                cx.listener(move |shell, _, _, cx| {
                    shell.open_knowledge(KnowledgePlace::People, cx);
                    shell.people_selected = Some(id.clone());
                }),
            )
        }
    };
    design::in_sight(button).into_any_element()
}

/// Where a result comes from and how old it is, as a person would say it.
fn comes_from(excerpt: Option<&Excerpt>, zone: &LocalZone, now: Timestamp) -> String {
    let Some(excerpt) = excerpt else {
        return "One of the people you know.".to_owned();
    };
    let when = |at: Timestamp| zone.ago_words(at, now);
    match &excerpt.citation {
        Citation::File { observed, .. } => {
            let read = when(read_at(*observed));
            if excerpt.first_line > 1 {
                format!(
                    "From the file {}, from line {} on. Sovra read it {read}.",
                    excerpt.title, excerpt.first_line
                )
            } else {
                format!("From the file {}. Sovra read it {read}.", excerpt.title)
            }
        }
        Citation::User { recorded, .. } => {
            let project = ["Original statement", "Quoted source"]
                .into_iter()
                .find_map(|kind| excerpt.provenance.split_once(kind))
                .and_then(|(before, _)| before.strip_suffix(" · "))
                .map_or_else(String::new, |project| {
                    format!(" in a chat of the project {project}")
                });
            let mut words = format!("You said this {}{project}.", when(*recorded));
            // Nobody should take a guess for their own words.
            if excerpt.provenance.contains("model interpretation") {
                words.push_str(" What Sovra made of it may be wrong.");
            }
            if excerpt.provenance.contains("supporting details changed") {
                words.push_str(" Something it rests on has changed since.");
            }
            words
        }
        Citation::Project { updated, .. } => {
            let changed = when(*updated);
            match excerpt.provenance.rsplit_once(" · ") {
                Some((project, kind)) if kind != "Project" => {
                    format!("{kind} in the project {project}, changed {changed}.")
                }
                _ => format!("A project of yours, changed {changed}."),
            }
        }
        Citation::Artifact { updated, .. } => {
            format!("From your saved work, changed {}.", when(*updated))
        }
    }
}

/// When a file was read. What the store writes is in seconds.
pub(super) fn read_at(observed: u64) -> Timestamp {
    Timestamp(
        i64::try_from(observed)
            .unwrap_or(i64::MAX)
            .saturating_mul(1_000),
    )
}

/// Brings the line that was just opened back into sight, once: closing the one
/// above it may have moved it up and away. Lies in the block of that line.
pub(super) fn brings_into_sight(shell: &Shell) -> impl IntoElement + use<> {
    let (bring, scroll, over) = (
        shell.explorer.bring.clone(),
        shell.knowledge_scroll.clone(),
        shell.explorer.box_at.clone(),
    );
    design::sight_probe(move |sight, window, _| {
        if !bring.take() {
            return;
        }
        let page = scroll.bounds();
        // The search box may float over the start of the page.
        let hidden = over
            .get()
            .map_or(Pixels::ZERO, |at| at.bottom() - page.top());
        let down = hidden.max(Pixels::ZERO) + sight.to_start();
        if down > Pixels::ZERO {
            design::scroll_by(&scroll, down);
            window.on_next_frame(|window, _| window.refresh());
        }
    })
}

impl Shell {
    /// Opens one of the things that were found, or closes it again.
    pub(super) fn open_found(&mut self, place: usize, cx: &mut Context<Self>) {
        let page = self.knowledge_scroll.bounds();
        let view = &mut self.explorer;
        view.whole = false;
        if view.opened == Some(place) {
            view.opened = None;
        } else {
            view.opened = Some(place);
            view.bring.set(true);
            // Beside a long list it starts where the person is reading, and not
            // far above it at the top of the list.
            let in_sight = view
                .box_at
                .get()
                .map_or(page.top(), |at| at.bottom().max(page.top()));
            view.beside_from = view
                .list_at
                .get()
                .map_or(Pixels::ZERO, |list| in_sight - list.top())
                .max(Pixels::ZERO);
        }
        cx.notify();
    }
}

#[cfg(test)]
mod words {
    use super::*;
    use sovra_core::{EpisodeId, file_index::PassageRef};

    const DAY: i64 = 86_400_000;

    fn excerpt(citation: Citation, title: &str, provenance: &str, first_line: u32) -> Excerpt {
        Excerpt {
            mask: None,
            citation,
            title: title.into(),
            provenance: provenance.into(),
            wording: "words".into(),
            first_line,
        }
    }

    fn said(provenance: &str) -> Excerpt {
        excerpt(
            Citation::User {
                source_id: EpisodeId("episode:1".into()),
                citation: "mem:1".into(),
                recorded: Timestamp(9 * DAY),
            },
            "Your statement",
            provenance,
            1,
        )
    }

    #[test]
    fn where_a_result_comes_from_is_said_without_a_name_from_inside_sovra() {
        let now = Timestamp(10 * DAY);
        let from = |one: &Excerpt| comes_from(Some(one), &LocalZone::utc(), now);
        let file = excerpt(
            Citation::File {
                reference: PassageRef {
                    root_id: "root".into(),
                    file_id: "file".into(),
                    version_id: "version".into(),
                    ordinal: 0,
                },
                observed: 9 * 86_400,
            },
            "trips/train.pdf",
            "Indexed file · lines 12–20",
            12,
        );
        assert_eq!(
            from(&file),
            "From the file trips/train.pdf, from line 12 on. Sovra read it yesterday."
        );
        assert_eq!(
            from(&said("Original statement · mem:1 · version 1 · bytes 0–9")),
            "You said this yesterday."
        );
        assert_eq!(
            from(&said(
                "Garden party · Quoted source for mem:1 · model interpretation · learned today"
            )),
            "You said this yesterday in a chat of the project Garden party. What Sovra made of it may be wrong."
        );
        let note = excerpt(
            Citation::Project {
                id: "garden".into(),
                node: "node".into(),
                updated: Timestamp(9 * DAY),
            },
            "Cake",
            "Garden party · Note",
            1,
        );
        assert_eq!(
            from(&note),
            "Note in the project Garden party, changed yesterday."
        );
        assert_eq!(
            comes_from(None, &LocalZone::utc(), now),
            "One of the people you know."
        );
    }
}

//! Where the matches of one search agree: an amount or a thing that stands in
//! more than one of them, and the line it stands on in each. It is a list with
//! names and not a drawing, so it reads the same with the keyboard, a screen
//! reader and a phone.

use super::*;
use crate::knowledge_view::parts::finding_words;
use parts::{Line, State};
use sovra_core::{
    LocalZone,
    knowledge_analysis::{Excerpt, SourceLine, SourceReading},
};

#[derive(Default)]
pub(super) struct Matches {
    /// Every place is listed, and not only what several of them share.
    every: bool,
    /// Which shared thing is open.
    link: Option<usize>,
    /// The line that is read.
    line: Option<SourceLine>,
}

impl Matches {
    pub(super) fn of(report: &Exploration) -> Self {
        Self {
            every: report.shared.is_empty(),
            link: (!report.shared.is_empty()).then_some(0),
            line: None,
        }
    }
}

/// A note about the links alone. It is told where the links are.
pub(super) fn is_about_links(note: &str) -> bool {
    note.contains("linked identifier paths")
}

/// What several places share, in words. The rules behind it write a name with
/// the list it comes from before it: `food:orange → food:grown_by → farm:g1`.
fn in_words(label: &str) -> String {
    if let Some(amount) = label.strip_prefix("Equivalent reading of ") {
        return format!("The same amount: {amount}");
    }
    let plain = |name: &str| {
        name.rsplit_once(':')
            .map_or(name, |(_, name)| name)
            .replace('_', " ")
    };
    match label.split(" → ").collect::<Vec<_>>().as_slice() {
        [first, by, second, then, third] => format!(
            "{} · {} {} · {} {}",
            plain(first),
            plain(by),
            plain(second),
            plain(then),
            plain(third)
        ),
        _ => label.to_owned(),
    }
}

const fn origin(citation: &Citation) -> (&'static str, IconName) {
    match citation {
        Citation::Project { .. } => ("Project", IconName::Folder),
        Citation::File { .. } => ("File", IconName::FileText),
        Citation::User { .. } => ("About you", IconName::Brain),
        Citation::Artifact { .. } => ("Saved work", IconName::LibraryBig),
    }
}

/// Where a place is and how old its wording is, exact enough to check it: the
/// time with its offset, and which version of a file was read.
fn to_check(excerpt: &Excerpt, zone: &LocalZone) -> String {
    let (words, at, version) = match &excerpt.citation {
        Citation::File {
            reference,
            observed,
        } => (
            "Read",
            opened::read_at(*observed),
            format!(" · Version {} of the file", reference.version_id),
        ),
        Citation::User { recorded, .. } => ("Said", *recorded, String::new()),
        Citation::Project { updated, .. } | Citation::Artifact { updated, .. } => {
            ("Saved", *updated, String::new())
        }
    };
    format!(
        "{words} {}{version} · {}",
        zone.rfc3339(at),
        excerpt.provenance
    )
}

fn count(places: usize, links: usize) -> String {
    let places = match places {
        1 => "1 place was read".to_owned(),
        count => format!("{count} places were read"),
    };
    match links {
        0 => format!("{places}. Nothing stands in more than one of them."),
        1 => format!("{places}, and 1 thing stands in more than one of them."),
        links => format!("{places}, and {links} things stand in more than one of them."),
    }
}

/// The quiet press at the end of the results, and what it opens.
pub(super) fn section(shell: &Shell, shown: &Shown, cx: &mut Context<Shell>) -> Option<AnyElement> {
    let report = &shown.report;
    if report.readings.is_empty() {
        return None;
    }
    let t = design::tokens(cx);
    let open = shell.explorer.analysis_open;
    let press = design::text_button("explore-analysis", "Where the matches agree", cx)
        .icon(if open {
            IconName::ChevronDown
        } else {
            IconName::ChevronRight
        })
        .toggled(open)
        .on_click(cx.listener(|shell, _, _, cx| {
            shell.explorer.analysis_open = !shell.explorer.analysis_open;
            cx.notify();
        }));
    Some(
        v_flex()
            .id("explore-agree")
            .test_support()
            .role(Role::Group)
            .aria_label("Where the matches agree")
            .w_full()
            .min_w_0()
            .gap(t.space.small)
            .child(h_flex().px(t.space.small).child(design::in_sight(press)))
            .when(open, |section| section.child(matches(shell, shown, cx)))
            .into_any_element(),
    )
}

fn matches(shell: &Shell, shown: &Shown, cx: &mut Context<Shell>) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let map = &shell.explorer.map;
    let report = &shown.report;
    let told = count(report.readings.len(), report.shared.len());
    let more = report
        .notices
        .iter()
        .any(|note| is_about_links(note))
        .then(|| {
            parts::caption(
                "explore-map-more",
                "Only the first 16 links between names are shown. Search with more exact words to see others.",
                cx,
            )
        });
    let views = h_flex()
        .w_full()
        .min_w_0()
        .flex_wrap()
        .gap(t.space.compact)
        .children(
            [
                ("explore-map", "What agrees", false),
                ("explore-map-all", "Every place", true),
            ]
            .map(|(id, label, every)| {
                design::in_sight(
                    design::library::tab(id, label, map.every == every, cx)
                        .disabled(!every && report.shared.is_empty())
                        .on_click(cx.listener(move |shell, _, _, cx| {
                            shell.explorer.map.every = every;
                            shell.explorer.map.line = None;
                            cx.notify();
                        })),
                )
            }),
        );
    let lines: Vec<AnyElement> = if map.every {
        (0..report.readings.len())
            .map(|reading| {
                let line = SourceLine { reading, line: 1 };
                place(shell, shown, reading, line, cx)
            })
            .collect()
    } else {
        (0..report.shared.len())
            .map(|link| shared(shell, shown, link, cx))
            .collect()
    };
    v_flex()
        .w_full()
        .min_w_0()
        .gap(t.space.small)
        .child(
            v_flex()
                .w_full()
                .min_w_0()
                .gap(t.space.small)
                .px(t.space.small)
                .child(parts::caption("explore-map-count", told, cx))
                .children(more)
                .child(views),
        )
        .child(
            v_flex()
                .id("explore-agree-list")
                .test_support()
                .role(Role::Group)
                .aria_label(if map.every {
                    "Every place"
                } else {
                    "What agrees"
                })
                .w_full()
                .min_w_0()
                .gap(t.space.hair)
                .children(lines),
        )
}

/// One thing that stands in several places, and those places when it is open.
fn shared(shell: &Shell, shown: &Shown, link: usize, cx: &mut Context<Shell>) -> AnyElement {
    let t = design::tokens(cx);
    let Some(thing) = shown.report.shared.get(link) else {
        return div().into_any_element();
    };
    let open = shell.explorer.map.link == Some(link);
    let name = in_words(&thing.label);
    let detail = format!("On {} lines", thing.sources.len());
    let press = parts::line(
        ("explore-connection", link),
        format!("{name}. {detail}"),
        Line {
            icon: IconName::Link,
            state: State::Fine,
            name: name.clone().into(),
            detail: detail.into(),
            told: None,
        },
        open,
        cx,
    )
    .toggled(open)
    .on_click(cx.listener(move |shell, _, _, cx| {
        let map = &mut shell.explorer.map;
        map.link = (map.link != Some(link)).then_some(link);
        map.line = None;
        cx.notify();
    }));
    let places =
        open.then(|| {
            v_flex()
                .w_full()
                .min_w_0()
                .pl(t.space.large)
                .gap(t.space.hair)
                .when(
                    name != thing.label && thing.label.contains(" → "),
                    |list| {
                        list.child(div().w_full().min_w_0().px(t.space.small).child(
                            parts::caption(
                                "explore-connection-written",
                                format!("As it is written: {}", thing.label),
                                cx,
                            ),
                        ))
                    },
                )
                .children(
                    thing
                        .sources
                        .iter()
                        .enumerate()
                        .map(|(node, line)| place(shell, shown, node, *line, cx)),
                )
        });
    v_flex()
        .w_full()
        .min_w_0()
        .gap(t.space.hair)
        .child(parts::row(cx).child(design::in_sight(press)))
        .children(places)
        .into_any_element()
}

fn wording(reading: &SourceReading, line: SourceLine) -> String {
    reading
        .excerpt
        .wording
        .lines()
        .nth(line.line.saturating_sub(1) as usize)
        .unwrap_or_default()
        .trim()
        .to_owned()
}

/// One line of one place, and what Sovra saw there when it is open.
fn place(
    shell: &Shell,
    shown: &Shown,
    node: usize,
    line: SourceLine,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let t = design::tokens(cx);
    let Some(reading) = shown.report.readings.get(line.reading) else {
        return div().into_any_element();
    };
    let excerpt = &reading.excerpt;
    let open = shell.explorer.map.line == Some(line);
    let (from, icon) = origin(&excerpt.citation);
    let number = excerpt
        .first_line
        .saturating_add(line.line.saturating_sub(1));
    let words = wording(reading, line);
    let detail = format!("{from} · Line {number}");
    let press = parts::line(
        ("explore-map-source", node),
        format!("{}. {detail}. {words}", excerpt.title),
        Line {
            icon,
            state: State::Fine,
            name: excerpt.title.clone().into(),
            detail: if words.is_empty() {
                detail.into()
            } else {
                format!("{detail} · “{words}”").into()
            },
            told: None,
        },
        open,
        cx,
    )
    .toggled(open)
    .on_click(cx.listener(move |shell, _, _, cx| {
        let map = &mut shell.explorer.map;
        map.line = (map.line != Some(line)).then_some(line);
        cx.notify();
    }));
    v_flex()
        .w_full()
        .min_w_0()
        .gap(t.space.hair)
        .child(parts::row(cx).child(design::in_sight(press)))
        .children(open.then(|| seen(shell, shown, reading, line, words, cx)))
        .into_any_element()
}

/// The line itself, what Sovra saw in the wording around it, what is needed to
/// check it, and the way to the place.
fn seen(
    shell: &Shell,
    shown: &Shown,
    reading: &SourceReading,
    line: SourceLine,
    words: String,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let t = design::tokens(cx);
    let excerpt = &reading.excerpt;
    let check = to_check(excerpt, &shell.workspace().local_zone_or_utc());
    let findings = reading
        .analysis
        .findings
        .iter()
        .enumerate()
        .map(|(i, finding)| {
            let first = excerpt
                .first_line
                .saturating_add(finding.from.saturating_sub(1));
            let last = excerpt
                .first_line
                .saturating_add(finding.to.saturating_sub(1));
            let lines = if first == last {
                format!("line {first}")
            } else {
                format!("lines {first} to {last}")
            };
            let (kind, ..) = finding_words(finding.kind);
            let words = format!("{kind}, {lines}: {}", finding.detail);
            div()
                .id(SharedString::from(format!(
                    "explore-finding-{}-{i}",
                    line.reading
                )))
                .test_support()
                .role(Role::Note)
                .aria_label(words.clone())
                .w_full()
                .min_w_0()
                .whitespace_normal()
                .sovra_text(TextRole::Detail, cx)
                .child(design::paragraph(words))
        })
        .collect::<Vec<_>>();
    let there = shown
        .found
        .iter()
        .position(|one| one.reading == Some(line.reading))
        .and_then(|place| Some(opened::goes_there(place, shown.found.get(place)?, cx)));
    v_flex()
        .id("explore-line")
        .test_support()
        .role(Role::Group)
        .aria_label(excerpt.title.clone())
        .w_full()
        .min_w_0()
        .items_start()
        .gap(t.space.small)
        .p(t.space.medium)
        .mb(t.space.small)
        .sovra_surface(Surface::Matte, cx)
        .child(
            div()
                .id("explore-line-wording")
                .test_support()
                .role(Role::Note)
                .aria_label(words.clone())
                .w_full()
                .min_w_0()
                .whitespace_normal()
                .sovra_text(TextRole::Body, cx)
                .child(design::paragraph(words)),
        )
        .children(findings)
        .child(parts::caption("explore-line-check", check, cx))
        .children(there)
        .into_any_element()
}

#[cfg(test)]
mod words {
    use super::*;

    #[test]
    fn what_agrees_is_said_in_words() {
        assert_eq!(
            in_words("Equivalent reading of 0.5 kg"),
            "The same amount: 0.5 kg"
        );
        assert_eq!(
            in_words("food:orange → food:grown_by → farm:g1 → place:located_in → place:orchard"),
            "orange · grown by g1 · located in orchard"
        );
        assert_eq!(in_words("something else"), "something else");
    }

    #[test]
    fn the_count_says_what_was_read_and_what_is_shared() {
        assert_eq!(
            count(3, 1),
            "3 places were read, and 1 thing stands in more than one of them."
        );
        assert_eq!(
            count(1, 0),
            "1 place was read. Nothing stands in more than one of them."
        );
    }
}

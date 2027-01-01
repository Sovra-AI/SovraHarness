//! Everyone a person can message, in one place, and what is known of each.

use super::*;

fn send_people(command: ConnectionCommand, cx: &mut Context<Shell>) {
    let _ = cx
        .global::<RuntimeClient>()
        .0
        .send(Command::Connections(command));
    cx.notify();
}

const PEOPLE_INTRO: &str = "Everyone you can message, in one place. The same person can be on a phone number, WhatsApp, Telegram, and email. WhatsApp groups you are in are listed separately and are never answered automatically.";
const PEOPLE_SAFETY: &str = "Nothing is sent until you press Send.";
const PEOPLE_JOIN: &str = "A shared first name does not make two people the same. Join two cards only when you know they are one person.";
const PEOPLE_TELEGRAM: &str =
    "Telegram only knows chats that have already written to your bot, or a chat you add here.";
const GROUPS_INTRO: &str = "WhatsApp groups you are in. Sovra does not answer group chats automatically. Message this group opens a review; nothing is sent until you press Send.";

/// Knowledge → People: a search box, a compact list of rows, and one open row
/// with the message box and actions. Hundreds of synced contacts stay readable
/// because only one person is ever expanded and the list is paged.
pub(super) fn render(shell: &Shell, cx: &mut Context<Shell>) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let book = &shell.workspace().connections.people;
    let groups = &shell.workspace().connections.groups;
    let query = shell.people_search_input.read(cx).value().trim().to_owned();
    // The search is worked out when the query or the list changes, not on
    // every redraw of the window: a synced phone book holds thousands.
    let (found, matches) = {
        let mut list = shell.people_list.borrow_mut();
        list.sync(shell.people_revision, book, &query);
        let found = list.matches.len();
        let shown: Vec<&sovra_core::Person> = list
            .matches
            .iter()
            .take(shell.people_shown)
            .filter_map(|place| book.people.get(*place))
            .collect();
        (found, shown)
    };
    let total = book.people.len();
    let mut page = v_flex()
        .id("people-list")
        .test_support()
        .w_full()
        .min_w_0()
        .gap(t.space.medium)
        .child(
            div()
                .id("people-intro")
                .test_support()
                .aria_label(format!("People. {PEOPLE_INTRO}"))
                .child(design::page_header("People", PEOPLE_INTRO, cx)),
        );
    if total == 0 {
        let note = book
            .note
            .clone()
            .unwrap_or_else(|| sovra_core::EMPTY_PEOPLE_NOTE.to_owned());
        page = page.child(
            div()
                .id("people-empty")
                .test_support()
                .aria_label(note.clone())
                .sovra_text(TextRole::Body, cx)
                .child(note),
        );
    } else {
        page = page.child(
            Input::new(&shell.people_search_input)
                .id("people-search")
                .prefix(Icon::new(IconName::Search).small())
                .cleanable(true)
                .aria_label("Find someone by name, number or app"),
        );
        let count = match (query.is_empty(), found) {
            (true, _) => format!("{total} {}", plural(total, "person", "people")),
            (false, 0) => format!(
                "No one matches “{query}”. Try part of a name, or a few digits of a number."
            ),
            (false, found) => format!("{found} of {total} match “{query}”"),
        };
        page = page.child(
            div()
                .id("people-count")
                .test_support()
                .role(gpui_kit::Role::Status)
                .aria_label(count.clone())
                .sovra_text(TextRole::Caption, cx)
                .text_color(t.text_secondary)
                .child(count),
        );
        if !matches.is_empty() {
            let shown = matches.len();
            let mut rows = v_flex()
                .id("people-rows")
                .test_support()
                .w_full()
                .min_w_0()
                .sovra_surface(Surface::Matte, cx)
                .p(t.space.compact)
                .gap(t.space.hair);
            for (index, person) in matches.iter().enumerate() {
                rows = rows.child(render_person(shell, person, index, book, cx));
            }
            page = page.child(rows);
            let more = found - shown;
            if more > 0 {
                let label = format!("Show {} more", more.min(sovra_core::PEOPLE_PAGE));
                page = page.child(
                    design::button("people-show-more", label.clone(), cx)
                        .accessibility_label(label)
                        .on_click(cx.listener(|shell, _, _, cx| {
                            shell.people_shown += sovra_core::PEOPLE_PAGE;
                            cx.notify();
                        })),
                );
            }
        }
    }
    // One prepared term for every group, and a page of rows like the people
    // above: a phone can be in hundreds of groups.
    let wanted = sovra_core::text_search::Needle::new(&query);
    let mut matching = groups
        .iter()
        .filter(|group| wanted.found_in(&group.subject))
        .enumerate();
    let groups: Vec<(usize, &sovra_core::SyncedGroup)> =
        matching.by_ref().take(shell.people_groups_shown).collect();
    let more_groups = matching.count();
    if !groups.is_empty() {
        page = page
            .child(
                div()
                    .sovra_text(TextRole::SectionTitle, cx)
                    .child("WhatsApp groups"),
            )
            .child(
                div()
                    .id("whatsapp-groups-intro")
                    .test_support()
                    .aria_label(GROUPS_INTRO)
                    .sovra_text(TextRole::Caption, cx)
                    .text_color(t.text_secondary)
                    .child(GROUPS_INTRO),
            );
        let mut rows = v_flex()
            .id("whatsapp-group-rows")
            .test_support()
            .w_full()
            .min_w_0()
            .sovra_surface(Surface::Matte, cx)
            .p(t.space.compact)
            .gap(t.space.hair);
        for (index, group) in groups {
            rows = rows.child(render_group(shell, group, index, cx));
        }
        page = page.child(rows);
        if more_groups > 0 {
            let label = format!(
                "Show {} more groups",
                more_groups.min(sovra_core::PEOPLE_PAGE)
            );
            page = page.child(
                design::button("whatsapp-groups-show-more", label.clone(), cx)
                    .accessibility_label(label)
                    .on_click(cx.listener(|shell, _, _, cx| {
                        shell.people_groups_shown += sovra_core::PEOPLE_PAGE;
                        cx.notify();
                    })),
            );
        }
    }
    page
}

/// One person on the home page: their initials and their name.
pub(super) fn face(
    index: usize,
    person: &sovra_core::Person,
    cx: &Context<Shell>,
) -> gpui_kit::component::button::Button {
    let t = design::tokens(cx);
    design::button(("knowledge-face", index), "", cx)
        .ghost()
        .h_auto()
        .max_w_full()
        .min_w_0()
        .gap(t.space.small)
        .p(t.space.compact)
        .accessibility_label(person.title())
        .child(badge(Some(person.initials()), cx))
        .child(
            div()
                .min_w_0()
                .truncate()
                .sovra_text(TextRole::Body, cx)
                .child(person.title()),
        )
}

/// What the People list last worked out, kept while the address book, the
/// search and the open person stay the same.
#[derive(Default)]
pub(crate) struct PeopleListCache {
    /// The address book's revision and size, and the search, this was made for.
    key: Option<(u64, usize, String)>,
    /// Places in the address book of everyone the search finds.
    matches: Vec<usize>,
    /// The open person and the places of the cards that may be the same person.
    duplicates: Option<(String, Vec<usize>)>,
    /// How many times the list was searched; tests check a redraw adds none.
    #[cfg(test)]
    pub(crate) searches: usize,
}

impl PeopleListCache {
    fn sync(&mut self, revision: u64, book: &sovra_core::PeopleBook, query: &str) {
        if self.key.as_ref().is_some_and(|(at, size, asked)| {
            *at == revision && *size == book.people.len() && asked == query
        }) {
            return;
        }
        self.matches = book.search_places(query);
        // The same people may now sit at other places.
        self.duplicates = None;
        self.key = Some((revision, book.people.len(), query.to_owned()));
        #[cfg(test)]
        {
            self.searches += 1;
        }
    }

    /// Places of the cards that may be the same person as `id`. Call after
    /// [`Self::sync`] for the same book.
    fn duplicates(&mut self, book: &sovra_core::PeopleBook, id: &str) -> &[usize] {
        if self.duplicates.as_ref().is_none_or(|(open, _)| open != id) {
            self.duplicates = Some((id.to_owned(), book.possible_duplicate_places(id, 5)));
        }
        self.duplicates
            .as_ref()
            .map_or(&[], |(_, places)| places.as_slice())
    }
}

fn plural(count: usize, one: &'static str, many: &'static str) -> &'static str {
    if count == 1 { one } else { many }
}

/// The round badge at the start of a row: initials for a person, a group icon.
fn badge(text: Option<String>, cx: &Context<Shell>) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let theme = cx.theme();
    let primary = theme.primary;
    let badge = h_flex()
        .flex_shrink_0()
        .size(t.layout.profile_avatar)
        .rounded(t.radius.pill)
        .items_center()
        .justify_center()
        .bg(t.subtle)
        .border_1()
        .border_color(t.material_border)
        .text_color(primary);
    match text {
        Some(text) => badge
            .child(
                div()
                    .sovra_text(TextRole::Caption, cx)
                    .text_color(primary)
                    .child(text),
            )
            .into_any_element(),
        None => badge
            .child(Icon::new(IconName::Users).small().text_color(primary))
            .into_any_element(),
    }
}

/// One compact list row: badge, name and how to reach them. Clicking opens it.
fn row_shell(
    id: impl Into<gpui_kit::ElementId>,
    open: bool,
    cx: &Context<Shell>,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    let t = design::tokens(cx);
    let hover = t.subtle;
    let row = v_flex()
        .id(id)
        .role(gpui_kit::Role::Button)
        .w_full()
        .min_w_0()
        .px(t.space.small)
        .py(t.space.compact)
        .gap(t.space.small)
        .rounded(t.radius.card)
        .cursor_pointer();
    if open {
        row.sovra_surface(Surface::Elevated, cx)
    } else {
        row.hover(move |style| style.bg(hover))
    }
}

fn row_heading(
    badge_text: Option<String>,
    title: String,
    caption: (gpui_kit::ElementId, String),
    open: bool,
    trailing: Option<gpui_kit::AnyElement>,
    cx: &Context<Shell>,
) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let (caption_id, caption) = caption;
    h_flex()
        .w_full()
        .min_w_0()
        .gap(t.space.small)
        .items_center()
        .child(badge(badge_text, cx))
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .min_w_0()
                        .sovra_text(TextRole::Body, cx)
                        .text_ellipsis()
                        .child(title),
                )
                .child(
                    div()
                        .id(caption_id)
                        .test_support()
                        .min_w_0()
                        .aria_label(caption.clone())
                        .sovra_text(TextRole::Caption, cx)
                        .text_color(t.text_secondary)
                        .text_ellipsis()
                        .child(caption),
                ),
        )
        .children(trailing)
        .child(
            Icon::new(if open {
                IconName::ChevronDown
            } else {
                IconName::ChevronRight
            })
            .small()
            .text_color(t.text_secondary),
        )
}

/// The message box and its safety note, shared by an open person or group.
fn message_box(shell: &Shell, cx: &Context<Shell>) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    v_flex()
        .w_full()
        .min_w_0()
        .gap(t.space.compact)
        .child(
            Input::new(&shell.people_message_input)
                .id("people-message")
                .aria_label("Write a message"),
        )
        .child(
            div()
                .id("people-safety")
                .test_support()
                .aria_label(PEOPLE_SAFETY)
                .sovra_text(TextRole::Caption, cx)
                .text_color(t.text_secondary)
                .child(PEOPLE_SAFETY),
        )
}

fn toggle_open(shell: &mut Shell, id: &str, cx: &mut Context<Shell>) {
    if shell.people_selected.as_deref() == Some(id) {
        shell.people_selected = None;
    } else {
        shell.people_selected = Some(id.to_owned());
    }
    cx.notify();
}

fn render_group(
    shell: &Shell,
    group: &sovra_core::SyncedGroup,
    index: usize,
    cx: &mut Context<Shell>,
) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let title = if group.subject.is_empty() {
        "WhatsApp group".to_owned()
    } else {
        group.subject.clone()
    };
    let open = shell.people_selected.as_deref() == Some(group.id.as_str());
    let toggle_id = group.id.clone();
    let mut row = row_shell(("whatsapp-group-card", index), open, cx)
        .aria_label(format!("{title}. WhatsApp group."))
        .on_click(cx.listener(move |shell, _, _, cx| toggle_open(shell, &toggle_id, cx)))
        .child(row_heading(
            None,
            title,
            (
                ("whatsapp-group-kind", index).into(),
                "WhatsApp group".to_owned(),
            ),
            open,
            None,
            cx,
        ));
    if open {
        let group_id = group.id.clone();
        row = row.child(
            v_flex()
                .id(("whatsapp-group-open", index))
                .w_full()
                .min_w_0()
                .gap(t.space.small)
                // Typing in the open row must not close it.
                .on_click(|_, _, cx| cx.stop_propagation())
                .child(message_box(shell, cx))
                .child(
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .flex_wrap()
                        .gap(t.space.small)
                        .child(
                            design::primary_button(
                                ("whatsapp-group-prepare", index),
                                "Message this group",
                                cx,
                            )
                            .accessibility_label("Message this group")
                            .on_click(cx.listener(
                                move |shell, _, _, cx| {
                                    let text =
                                        shell.people_message_input.read(cx).value().to_string();
                                    shell.people_open_review = Some(text.clone());
                                    let session_id = shell.workspace().session_id.clone();
                                    send_people(
                                        ConnectionCommand::PrepareMessage {
                                            session_id,
                                            channel: ChannelKind::WhatsApp,
                                            recipient: group_id.clone(),
                                            text,
                                        },
                                        cx,
                                    );
                                },
                            )),
                        ),
                )
                .child(
                    div()
                        .id(("whatsapp-group-id", index))
                        .test_support()
                        .w_full()
                        .min_w_0()
                        .whitespace_normal()
                        .aria_label(group.id.clone())
                        .sovra_text(TextRole::Caption, cx)
                        .text_color(t.text_secondary)
                        .child(format!("Group address {}", group.id)),
                ),
        );
    }
    row.test_support()
}

fn render_person(
    shell: &Shell,
    person: &sovra_core::Person,
    index: usize,
    book: &sovra_core::PeopleBook,
    cx: &mut Context<Shell>,
) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let connected = reach_summary(person);
    let open = shell.people_selected.as_deref() == Some(person.id.as_str());
    let toggle_id = person.id.clone();
    let mut row = row_shell(("person-card", index), open, cx)
        .aria_label(format!("{}. {connected}", person.title()))
        .on_click(cx.listener(move |shell, _, _, cx| toggle_open(shell, &toggle_id, cx)))
        .child(row_heading(
            Some(person.initials()),
            person.title(),
            (("person-channels", index).into(), connected),
            open,
            None,
            cx,
        ));
    if !open {
        return row.test_support();
    }
    let mut actions = h_flex().w_full().min_w_0().flex_wrap().gap(t.space.small);
    if person.channel_labels().contains(&"WhatsApp") {
        let person_id = person.id.clone();
        actions = actions.child(
            design::primary_button(("person-prepare", index), "Message on WhatsApp", cx)
                .accessibility_label("Message on WhatsApp")
                .on_click(cx.listener(move |shell, _, _, cx| {
                    let text = shell.people_message_input.read(cx).value().to_string();
                    shell.people_open_review = Some(text.clone());
                    let session_id = shell.workspace().session_id.clone();
                    send_people(
                        ConnectionCommand::PrepareMessage {
                            session_id,
                            channel: ChannelKind::WhatsApp,
                            recipient: format!("person:{person_id}"),
                            text,
                        },
                        cx,
                    );
                })),
        );
    }
    row = row.child(
        v_flex()
            .id(("person-open", index))
            .w_full()
            .min_w_0()
            .gap(t.space.medium)
            // Typing in the open row must not close it.
            .on_click(|_, _, cx| cx.stop_propagation())
            .child(message_box(shell, cx))
            .child(actions)
            .child(render_reach_editor(shell, person, cx))
            .children(render_join(shell, person, book, cx))
            .child(
                div()
                    .id("people-join-hint")
                    .test_support()
                    .aria_label(PEOPLE_JOIN)
                    .sovra_text(TextRole::Caption, cx)
                    .text_color(t.text_secondary)
                    .child(PEOPLE_JOIN),
            ),
    );
    row.test_support()
}

/// Inside the open row: cards whose names share a word with this person, each
/// with one button to join them. Hidden when there is no likely duplicate.
fn render_join(
    shell: &Shell,
    person: &sovra_core::Person,
    book: &sovra_core::PeopleBook,
    cx: &mut Context<Shell>,
) -> Option<impl IntoElement + use<>> {
    let t = design::tokens(cx);
    // Worked out once for the open person, not on every redraw.
    let candidates: Vec<&sovra_core::Person> = shell
        .people_list
        .borrow_mut()
        .duplicates(book, &person.id)
        .iter()
        .filter_map(|place| book.people.get(*place))
        .collect();
    if candidates.is_empty() {
        return None;
    }
    let mut buttons = h_flex().w_full().min_w_0().flex_wrap().gap(t.space.small);
    for (index, other) in candidates.into_iter().enumerate() {
        let keep = person.id.clone();
        let merge = other.id.clone();
        let label = format!("Same person as {}", other.title());
        buttons = buttons.child(
            design::button(("person-link", index), label.clone(), cx)
                .small()
                .accessibility_label(label)
                .on_click(cx.listener(move |_shell, _, _, cx| {
                    send_people(
                        ConnectionCommand::LinkPeople {
                            keep: keep.clone(),
                            merge: merge.clone(),
                        },
                        cx,
                    );
                })),
        );
    }
    Some(
        v_flex()
            .id("people-join")
            .test_support()
            .w_full()
            .min_w_0()
            .gap(t.space.compact)
            .child(
                div()
                    .sovra_text(TextRole::Caption, cx)
                    .child(format!("Is {} also one of these cards?", person.title())),
            )
            .child(buttons),
    )
}

/// "More ways to reach …", inside the open person's row.
fn render_reach_editor(
    shell: &Shell,
    person: &sovra_core::Person,
    cx: &mut Context<Shell>,
) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let prompt = format!("Add a way to reach {}.", person.title());
    let field = |input, id: &'static str, label: &'static str, button| {
        h_flex()
            .w_full()
            .min_w_0()
            .flex_wrap()
            .gap(t.space.small)
            .items_center()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(Input::new(input).id(id).aria_label(label)),
            )
            .child(button)
    };
    let email = design::button("people-add-email", "Add email", cx).on_click(cx.listener(
        |shell, _, _, cx| {
            let Some(person_id) = shell.people_selected.clone() else {
                return;
            };
            let value = shell.people_email_input.read(cx).value().to_string();
            send_people(
                ConnectionCommand::AttachHandle {
                    person_id,
                    reach: Reach::Email,
                    value,
                },
                cx,
            );
        },
    ));
    let telegram = design::button("people-add-telegram", "Add Telegram chat", cx).on_click(
        cx.listener(|shell, _, _, cx| {
            let Some(person_id) = shell.people_selected.clone() else {
                return;
            };
            let value = shell.people_telegram_input.read(cx).value().to_string();
            send_people(
                ConnectionCommand::AttachHandle {
                    person_id,
                    reach: Reach::Telegram,
                    value,
                },
                cx,
            );
        }),
    );
    v_flex()
        .id("people-reach")
        .test_support()
        .w_full()
        .min_w_0()
        .gap(t.space.compact)
        .child(
            div()
                .id("people-reach-prompt")
                .test_support()
                .aria_label(prompt.clone())
                .sovra_text(TextRole::Caption, cx)
                .child(prompt),
        )
        .child(field(
            &shell.people_email_input,
            "people-email",
            "Email address",
            email.into_any_element(),
        ))
        .child(field(
            &shell.people_telegram_input,
            "people-telegram",
            "Telegram chat you already know",
            telegram.into_any_element(),
        ))
        .child(
            div()
                .id("people-telegram-note")
                .test_support()
                .aria_label(PEOPLE_TELEGRAM)
                .sovra_text(TextRole::Caption, cx)
                .text_color(t.text_secondary)
                .child(PEOPLE_TELEGRAM),
        )
}

/// `WhatsApp +447700900111 · Email sam@school.example`, most direct first.
fn reach_summary(person: &sovra_core::Person) -> String {
    let parts: Vec<String> = [Reach::Phone, Reach::WhatsApp, Reach::Telegram, Reach::Email]
        .into_iter()
        .flat_map(|reach| {
            person
                .handles
                .iter()
                .filter(move |handle| handle.reach == reach)
                .map(move |handle| format!("{} {}", reach.label(), handle.label))
        })
        .collect();
    if parts.is_empty() {
        "No phone, WhatsApp, Telegram, or email saved yet".to_owned()
    } else {
        parts.join(" · ")
    }
}

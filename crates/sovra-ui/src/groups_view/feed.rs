//! Tab 1 — **Shared**: unified reverse-chronological feed of notes, binary files,
//! artifacts, live/snapshot projects, helpers, skills, and schedules, with an inline
//! composer (note + file attach + searchable audience picker) and idempotent local
//! import buttons (`Save to My Artifacts`, `Join Live Project`, `Add to Team/Skills/Schedules`).

use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Selectable as _, Sizable as _, button::ButtonVariants as _,
    h_flex, input::Input, v_flex,
};
use gpui_kit::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, div,
    prelude::FluentBuilder as _,
};
use sovra_core::artifacts::{ArtifactCommand, ArtifactDraft, ArtifactSource};
use sovra_core::group::{
    DetailStatus, FeedFilter, GroupCommand, GroupFeedKind, GroupProblem, OpHash, SharedArtifact,
    SharedDetail, SharedFile, SharedTemplate, Space, check_share,
};
use sovra_core::projects::SHARED_PROJECT;
use sovra_core::{Command, Timestamp, format_relative_time};

use crate::RuntimeClient;
use crate::design::{self, SovraStyled as _, Surface, TextRole};
use crate::models_view::{ModelsView, caption};

use super::{InviteMode, heading, now_millis, sent, sent_in, shared_skill, value, words};

fn format_bytes(bytes: u64) -> String {
    const KB: u64 = 1024;
    const MB: u64 = 1024 * 1024;
    if bytes >= MB {
        let tenths = ((bytes % MB) * 10) / MB;
        format!("{}.{tenths} MB", bytes / MB)
    } else if bytes >= KB {
        format!("{} KB", bytes.div_ceil(KB))
    } else {
        format!("{bytes} B")
    }
}

fn filter_label(filter: FeedFilter) -> &'static str {
    match filter {
        FeedFilter::All => "All",
        FeedFilter::Notes => "Notes",
        FeedFilter::FilesAndDocs => "Files & Docs",
        FeedFilter::Projects => "Projects",
        FeedFilter::HelpersAndSkills => "Helpers & Skills",
    }
}

const ALL_FILTERS: [FeedFilter; 5] = [
    FeedFilter::All,
    FeedFilter::Notes,
    FeedFilter::FilesAndDocs,
    FeedFilter::Projects,
    FeedFilter::HelpersAndSkills,
];

impl ModelsView {
    pub(super) fn render_shared_tab(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let mut root = v_flex()
            .id("groups-pane-notes")
            .test_support()
            .w_full()
            .min_w_0()
            .gap(t.space.medium);

        if let Some(notice) = self.groups.role_notice() {
            root = root.child(
                div()
                    .id("groups-role-notice")
                    .test_support()
                    .w_full()
                    .min_w_0()
                    .p(t.space.compact)
                    .sovra_surface(Surface::Subtle, cx)
                    .child(caption(notice, cx).w_full().min_w_0().whitespace_normal()),
            );
        }

        if self.groups.can_add() {
            root = root.child(self.render_composer(cx));
        }

        // Solo-group next-steps card when no other computer is linked yet
        let now = Timestamp(now_millis());
        if self
            .groups
            .group
            .as_ref()
            .is_some_and(|g| g.people.len() == 1)
            && self.groups.others_online(now).1 == 0
            && !self.groups.unified_feed(FeedFilter::All, "").is_empty()
        {
            root = root.child(self.render_solo_next_steps(cx));
        }

        // Always-available filter bar & search input
        root = root.child(
            v_flex()
                .id("groups-feed-controls")
                .test_support()
                .w_full()
                .gap(t.space.small)
                .child(h_flex().w_full().flex_wrap().gap(t.space.compact).children(
                    ALL_FILTERS.into_iter().map(|filter| {
                        let active = self.groups_form.feed_filter == filter;
                        let label = filter_label(filter);
                        design::button(("groups-filter", filter as usize), label, cx)
                            .small()
                            .selected(active)
                            .toggled(active)
                            .accessibility_label(format!("Filter shared items by {label}"))
                            .on_click(cx.listener(move |view, _, _, cx| {
                                view.groups_form.feed_filter = filter;
                                cx.notify();
                            }))
                    }),
                ))
                .child(
                    Input::new(&self.groups_form.find_feed)
                        .id("groups-find-note")
                        .aria_label("Search shared items in this group"),
                ),
        );

        root = root.child(self.render_feed_items(cx));
        root.into_any_element()
    }

    fn render_solo_next_steps(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let manage = self.groups.can_manage();
        v_flex()
            .id("groups-solo-next-steps")
            .test_support()
            .w_full()
            .min_w_0()
            .gap(t.space.small)
            .p(t.space.medium)
            .sovra_surface(Surface::Matte, cx)
            .child(heading("You're set up — add your next computer or person", cx))
            .child(words(
                "This group only has this computer so far. Link another computer you own or invite someone to start sharing.",
                cx,
            ))
            .child(
                h_flex()
                    .flex_wrap()
                    .gap(t.space.small)
                    .child(
                        design::primary_button(
                            "groups-solo-link-computer",
                            "Link my other computer",
                            cx,
                        )
                        .small()
                        .accessibility_label("Link another one of your computers")
                        .on_click(cx.listener(|view, _, _, cx| {
                            view.open_invite_modal(InviteMode::OwnDevice, cx);
                        })),
                    )
                    .when(manage, |row| {
                        row.child(
                            design::button("groups-solo-invite-person", "Invite someone", cx)
                                .small()
                                .accessibility_label("Invite someone to this group")
                                .on_click(cx.listener(|view, _, _, cx| {
                                    view.open_invite_modal(InviteMode::LinkAndQr, cx);
                                })),
                        )
                    }),
            )
            .into_any_element()
    }

    fn audience_label(&self) -> String {
        if let Some(dept_id) = self.groups_form.share_department
            && let Some(group) = &self.groups.group
            && let Some(dept) = group.departments.get(&dept_id)
        {
            return format!("Circle: {}", dept.name);
        }
        if let Some(person) = self.groups_form.share_with
            && let Some(group) = &self.groups.group
            && let Some(member) = group.people.get(&person)
        {
            return format!("Just {}", member.name);
        }
        "Everyone".to_owned()
    }

    fn render_composer(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let note_text = value(&self.groups_form.share, cx);
        let file_pending = self.groups_form.pending_file_path.clone();
        let sending = self.groups_form.pending_share_request.is_some()
            || self.groups_form.note_sending.is_some();
        let can_send = !sending && (file_pending.is_some() || !note_text.is_empty());
        let audience_open = self.groups_form.audience_open;
        let aud_label = self.audience_label();
        let aud_filter = value(&self.groups_form.audience_search, cx).to_lowercase();
        let my_person = self.groups.my_person();

        let mut card = v_flex()
            .id("groups-composer")
            .test_support()
            .w_full()
            .min_w_0()
            .gap(t.space.small)
            .p(t.space.medium)
            .sovra_surface(Surface::Matte, cx)
            .child(
                Input::new(&self.groups_form.share)
                    .id("groups-share-input")
                    .aria_label("Write a note to share with your group"),
            );

        if let Some(path) = &file_pending {
            let name = std::path::Path::new(path)
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("file")
                .to_owned();
            let sheet_path = path.clone();
            let sheet_name = name.clone();
            let sheet_caption = note_text;
            card = card.child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(t.space.small)
                    .p(t.space.compact)
                    .sovra_surface(Surface::Subtle, cx)
                    .child(
                        caption(format!("Attached: {name}"), cx)
                            .min_w_0()
                            .flex_1()
                            .truncate(),
                    )
                    .child(
                        h_flex()
                            .min_w_0()
                            .flex_wrap()
                            .gap(t.space.hair)
                            .child(
                                design::button(
                                    "groups-file-other-group",
                                    "Share to another group…",
                                    cx,
                                )
                                .ghost()
                                .xsmall()
                                .accessibility_label(format!("Share {name} to another group"))
                                .on_click(cx.listener(
                                    move |_, _, _, cx| {
                                        cx.emit(crate::models_view::OpenShareSheet(
                                            crate::group_share_sheet::ShareItem::File {
                                                path: sheet_path.clone(),
                                                file_name: sheet_name.clone(),
                                                mime_type: "application/octet-stream".into(),
                                                caption: sheet_caption.clone(),
                                            },
                                        ));
                                    },
                                )),
                            )
                            .child(
                                design::button("groups-clear-file", "Remove", cx)
                                    .ghost()
                                    .xsmall()
                                    .accessibility_label(format!("Remove attached file {name}"))
                                    .on_click(cx.listener(|view, _, _, cx| {
                                        view.groups_form.pending_file_path = None;
                                        view.groups_form.file_caption = None;
                                        cx.notify();
                                    })),
                            ),
                    ),
            );
        }

        card = card.child(
            h_flex()
                .w_full()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(t.space.small)
                .child(
                    h_flex()
                        .flex_wrap()
                        .gap(t.space.compact)
                        .child(
                            design::button("groups-attach-file", "Attach File", cx)
                                .small()
                                .ghost()
                                .accessibility_label("Attach a file to share with your group")
                                .on_click(cx.listener(|view, _, _, cx| {
                                    let paths = cx.prompt_for_paths(gpui_kit::PathPromptOptions {
                                        files: true,
                                        directories: false,
                                        multiple: false,
                                        prompt: Some("Choose a file to share".into()),
                                    });
                                    let entity = cx.entity().downgrade();
                                    cx.spawn(async move |_, cx| {
                                        if let Ok(Ok(Some(mut chosen))) = paths.await
                                            && let Some(first) = chosen.pop()
                                        {
                                            let path = first.to_string_lossy().into_owned();
                                            let _ = entity.update(cx, |view, cx| {
                                                view.groups_form.pending_file_path = Some(path);
                                                cx.notify();
                                            });
                                        }
                                    })
                                    .detach();
                                    let _ = view;
                                })),
                        )
                        .child(
                            design::button(
                                "groups-audience-toggle",
                                format!("To: {aud_label} ▾"),
                                cx,
                            )
                            .small()
                            .min_w_0()
                            .selected(audience_open)
                            .toggled(audience_open)
                            .accessibility_label(format!("Choose audience (currently {aud_label})"))
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.groups_form.audience_open = !view.groups_form.audience_open;
                                cx.notify();
                            })),
                        ),
                )
                .child(
                    design::primary_button(
                        "groups-share",
                        if sending { "Sharing…" } else { "Share" },
                        cx,
                    )
                    .small()
                    .disabled(!can_send)
                    .on_click(cx.listener(|view, _, _, cx| {
                        if view.groups_form.pending_share_request.is_some()
                            || view.groups_form.note_sending.is_some()
                        {
                            return;
                        }
                        let caption_or_text = value(&view.groups_form.share, cx);
                        if let Some(path) = view.groups_form.pending_file_path.clone() {
                            let Some(space) = view.current_space() else {
                                view.groups.problem = Some(GroupProblem::Other(
                                    "Sovra can’t tell who you are in this group, so \
                                     nothing was sent. Choose who gets it again."
                                        .into(),
                                ));
                                cx.notify();
                                return;
                            };
                            let file_name = std::path::Path::new(&path)
                                .file_name()
                                .and_then(|s| s.to_str())
                                .unwrap_or("file")
                                .to_owned();
                            let req = view.groups_form.alloc_request_id();
                            let cmd = GroupCommand::ShareFile {
                                path,
                                file_name,
                                mime_type: "application/octet-stream".into(),
                                caption: caption_or_text,
                                space,
                                request_id: Some(req),
                            };
                            if view.sent_to_shown(cmd, cx) {
                                view.groups_form.pending_share_request = Some(req);
                                view.groups_form.share_toast = None;
                            }
                            cx.notify();
                            return;
                        }
                        if check_share(&caption_or_text, &[]).is_err() {
                            return;
                        }
                        let command = match view.groups_form.share_department {
                            Some(department) => GroupCommand::ShareInDepartment {
                                department,
                                text: caption_or_text.clone(),
                                about: Vec::new(),
                            },
                            None => GroupCommand::Share {
                                text: caption_or_text.clone(),
                                about: Vec::new(),
                                with: view.groups_form.share_with,
                            },
                        };
                        if view.sent_to_shown(command, cx) {
                            let existing = view
                                .groups
                                .knowledge
                                .iter()
                                .filter(|d| Some(d.author) == view.groups.this_computer)
                                .map(|d| d.id)
                                .collect();
                            view.groups_form.note_sending = Some((caption_or_text, existing));
                            view.groups_form.note_status = Some("Sharing…".into());
                            view.groups_form.share_toast = None;
                        }
                        cx.notify();
                    })),
                ),
        );

        let status_text = if self.groups_form.share_toast.is_some() {
            "Shared notes stay private to your chosen audience.".into()
        } else {
            self.groups_form
                .note_status
                .clone()
                .unwrap_or_else(|| "Shared notes stay private to your chosen audience.".into())
        };
        card = card.child(
            caption(status_text.clone(), cx)
                .id("groups-share-status")
                .role(gpui_kit::Role::Status)
                .aria_label(status_text)
                .test_support(),
        );

        if audience_open && let Some(group) = &self.groups.group {
            let mut picker = v_flex()
                .id("groups-audience-picker")
                .test_support()
                .w_full()
                .min_w_0()
                .gap(t.space.compact)
                .p(t.space.compact)
                .sovra_surface(Surface::Subtle, cx)
                .child(
                    Input::new(&self.groups_form.audience_search)
                        .id("groups-audience-search")
                        .aria_label("Search circles or people"),
                )
                .child(
                    design::button("groups-audience-everyone", "Everyone in this group", cx)
                        .xsmall()
                        .selected(
                            self.groups_form.share_department.is_none()
                                && self.groups_form.share_with.is_none(),
                        )
                        .toggled(
                            self.groups_form.share_department.is_none()
                                && self.groups_form.share_with.is_none(),
                        )
                        .on_click(cx.listener(|view, _, _, cx| {
                            view.groups_form.share_department = None;
                            view.groups_form.share_with = None;
                            view.groups_form.audience_open = false;
                            cx.notify();
                        })),
                );
            let circles: Vec<_> = group
                .departments
                .iter()
                .filter(|(_, d)| {
                    my_person.is_some_and(|me| d.members.contains(&me))
                        && (aud_filter.is_empty() || d.name.to_lowercase().contains(&aud_filter))
                })
                .collect();
            if !circles.is_empty() {
                picker = picker.child(caption("Circles", cx)).child(
                    h_flex().flex_wrap().gap(t.space.hair).children(
                        circles.into_iter().enumerate().map(|(idx, (id, dept))| {
                            let dept_id = *id;
                            design::button(
                                ("groups-audience-circle", idx),
                                format!("Circle: {}", dept.name),
                                cx,
                            )
                            .xsmall()
                            .selected(self.groups_form.share_department == Some(dept_id))
                            .toggled(self.groups_form.share_department == Some(dept_id))
                            .on_click(cx.listener(
                                move |view, _, _, cx| {
                                    view.groups_form.share_department = Some(dept_id);
                                    view.groups_form.share_with = None;
                                    view.groups_form.audience_open = false;
                                    cx.notify();
                                },
                            ))
                        }),
                    ),
                );
            }
            let people: Vec<_> = self
                .groups
                .others()
                .into_iter()
                .filter(|(_, name)| {
                    aud_filter.is_empty() || name.to_lowercase().contains(&aud_filter)
                })
                .collect();
            if !people.is_empty() {
                picker = picker.child(caption("Just one person", cx)).child(
                    h_flex().flex_wrap().gap(t.space.hair).children(
                        people.into_iter().enumerate().map(|(idx, (pid, name))| {
                            design::button(
                                ("groups-audience-person", idx),
                                format!("Just {name}"),
                                cx,
                            )
                            .xsmall()
                            .selected(self.groups_form.share_with == Some(pid))
                            .toggled(self.groups_form.share_with == Some(pid))
                            .on_click(cx.listener(
                                move |view, _, _, cx| {
                                    view.groups_form.share_with = Some(pid);
                                    view.groups_form.share_department = None;
                                    view.groups_form.audience_open = false;
                                    cx.notify();
                                },
                            ))
                        }),
                    ),
                );
            }
            card = card.child(picker);
        }

        card.into_any_element()
    }

    fn render_feed_items(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let filter = self.groups_form.feed_filter;
        let query = value(&self.groups_form.find_feed, cx);
        let feed = self.groups.unified_feed(filter, &query);
        let now = Timestamp(now_millis());

        if feed.is_empty() {
            let solo = self
                .groups
                .group
                .as_ref()
                .is_some_and(|g| g.people.len() == 1)
                && self.groups.others_online(now).1 == 0;
            let manage = self.groups.can_manage();
            return v_flex()
                .id("groups-knowledge")
                .test_support()
                .w_full()
                .gap(t.space.small)
                .p(t.space.large)
                .sovra_surface(Surface::Subtle, cx)
                .child(words(
                    if query.is_empty() {
                        "Nothing shared here yet. Write a note, attach a file, or share from Chat, Artifacts, Projects, Skills, Team, or Schedules."
                    } else {
                        "Nothing in this group matches your search."
                    },
                    cx,
                ))
                .when(query.is_empty() && solo, |box_el| {
                    box_el.child(
                        h_flex()
                            .flex_wrap()
                            .gap(t.space.small)
                            .child(
                                design::primary_button(
                                    "groups-empty-link-computer",
                                    "Link my other computer",
                                    cx,
                                )
                                .small()
                                .accessibility_label("Link another one of your computers")
                                .on_click(cx.listener(|view, _, _, cx| {
                                    view.open_invite_modal(InviteMode::OwnDevice, cx);
                                })),
                            )
                            .when(manage, |row| {
                                row.child(
                                    design::button(
                                        "groups-empty-invite-person",
                                        "Invite someone",
                                        cx,
                                    )
                                    .small()
                                    .accessibility_label("Invite someone to this group")
                                    .on_click(cx.listener(|view, _, _, cx| {
                                        view.open_invite_modal(InviteMode::LinkAndQr, cx);
                                    })),
                                )
                            }),
                    )
                })
                .into_any_element();
        }

        let mut list = v_flex()
            .id("groups-knowledge")
            .test_support()
            .w_full()
            .min_w_0()
            .gap(t.space.small);

        let total = feed.len();
        let shown_count = total.min(self.groups_form.feed_shown);
        for (index, item) in feed.iter().take(shown_count).enumerate() {
            let card = match (item.kind, item.op) {
                (GroupFeedKind::Note, Some(op)) => {
                    if let Some(detail) = self.groups.knowledge.iter().find(|d| d.id == op) {
                        self.render_note_card(index, detail, now, cx)
                    } else {
                        continue;
                    }
                }
                (GroupFeedKind::File, Some(op)) => {
                    if let Some(file) = self.groups.files.iter().find(|f| f.id == op) {
                        self.render_file_card(index, file, now, cx)
                    } else {
                        continue;
                    }
                }
                (GroupFeedKind::Artifact, Some(op)) => {
                    if let Some(art) = self.groups.artifacts.iter().find(|a| a.id == op) {
                        self.render_artifact_card(index, art, now, cx)
                    } else {
                        continue;
                    }
                }
                (GroupFeedKind::Project, Some(op)) => {
                    if let Some(live) = self.groups.live_projects.iter().find(|p| p.latest_op == op)
                    {
                        self.render_live_project_card(index, live, now, cx)
                    } else if let Some(snap) = self
                        .groups
                        .artifacts
                        .iter()
                        .find(|a| a.id == op && a.language == SHARED_PROJECT)
                    {
                        self.render_snapshot_project_card(index, snap, now, cx)
                    } else {
                        continue;
                    }
                }
                (
                    GroupFeedKind::Helper | GroupFeedKind::Skill | GroupFeedKind::Schedule,
                    Some(op),
                ) => {
                    if let Some(tpl) = self.groups.templates.iter().find(|tpl| tpl.id == op) {
                        self.render_template_card(index, tpl, cx)
                    } else {
                        continue;
                    }
                }
                _ => Self::render_generic_card(
                    index,
                    &item.title,
                    &item.preview,
                    &item.shared_by,
                    cx,
                ),
            };
            list = list.child(card);
        }

        if total > shown_count {
            list = list.child(
                h_flex().justify_center().child(
                    design::button("groups-notes-more", "Show more", cx)
                        .small()
                        .ghost()
                        .on_click(cx.listener(|view, _, _, cx| {
                            view.groups_form.feed_shown += 20;
                            cx.notify();
                        })),
                ),
            );
        }

        list.into_any_element()
    }

    fn space_caption(&self, space: &Space) -> Option<String> {
        self.groups.space_label(space)
    }

    fn render_note_card(
        &self,
        index: usize,
        detail: &SharedDetail,
        now: Timestamp,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let shown = self.shown_group();
        let id = detail.id;
        let my_person = self.groups.my_person();
        let mine = detail.person.is_some() && detail.person == my_person;
        let manage = self.groups.can_manage();
        let redacted = matches!(detail.status, DetailStatus::Redacted);
        let withdrawn = matches!(detail.status, DetailStatus::Withdrawn);
        let space_badge = self.space_caption(&detail.space);
        let mut meta = format!(
            "Note · {} · {}",
            detail.shared_by,
            format_relative_time(detail.shared_at, now)
        );
        if !detail.agreed_by.is_empty() {
            use std::fmt::Write as _;
            let _ = write!(meta, " · {} agreed", detail.agreed_by.len());
        }

        let mut card = v_flex()
            .id(("groups-detail", index))
            .test_support()
            .w_full()
            .gap(t.space.compact)
            .p(t.space.medium)
            .sovra_surface(Surface::Subtle, cx)
            .child(
                h_flex()
                    .w_full()
                    .flex_wrap()
                    .items_center()
                    .gap(t.space.compact)
                    .child(caption(meta, cx))
                    .children(space_badge.map(|space| {
                        caption(format!("· {space}"), cx)
                            .id(("groups-detail-space", index))
                            .aria_label(space)
                            .test_support()
                    })),
            )
            .child(
                div()
                    .whitespace_normal()
                    .sovra_text(TextRole::Body, cx)
                    .text_color(if redacted || withdrawn {
                        t.text_secondary
                    } else {
                        cx.theme().foreground
                    })
                    .child(if redacted {
                        "Erased from the group.".to_owned()
                    } else {
                        detail.text.clone()
                    }),
            );

        if self.groups_form.correcting == Some(id) {
            card = card.child(
                h_flex()
                    .id(("groups-correct-form", index))
                    .test_support()
                    .w_full()
                    .min_w_0()
                    .flex_wrap()
                    .gap(t.space.small)
                    .child(
                        div().flex_1().min_w_0().child(
                            Input::new(&self.groups_form.correction)
                                .id("groups-correction-input")
                                .aria_label("Updated note text"),
                        ),
                    )
                    .child(
                        design::primary_button("groups-correction-save", "Save", cx)
                            .xsmall()
                            .disabled(value(&self.groups_form.correction, cx).is_empty())
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.submit_correction(cx);
                            })),
                    )
                    .child(
                        design::button("groups-correction-cancel", "Cancel", cx)
                            .ghost()
                            .xsmall()
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.groups_form.correcting = None;
                                cx.notify();
                            })),
                    ),
            );
        } else if !redacted && !withdrawn {
            let mut actions = h_flex().flex_wrap().gap(t.space.compact);
            if self.groups.can_add() {
                if !mine {
                    actions = actions.child(
                        design::button(("groups-agree", index), "Agree", cx)
                            .ghost()
                            .xsmall()
                            .on_click(cx.listener(move |_, _, _, cx| {
                                sent_in(shown, GroupCommand::Agree { detail: id }, cx);
                            })),
                    );
                }
                let current_text = detail.text.clone();
                actions = actions.child(
                    design::button(("groups-correct", index), "Correct", cx)
                        .ghost()
                        .xsmall()
                        .on_click(cx.listener(move |view, _, window, cx| {
                            view.groups_form.correction.update(cx, |input, cx| {
                                input.set_value(current_text.clone(), window, cx);
                            });
                            view.groups_form.correcting = Some(id);
                            cx.notify();
                        })),
                );
            }
            if mine || manage {
                if self.groups_form.confirm_erase == Some(id) {
                    actions = actions
                        .child(caption("Erase from all computers?", cx))
                        .child(
                            design::button(("groups-erase-yes", index), "Yes, erase", cx)
                                .xsmall()
                                .danger()
                                .on_click(cx.listener(move |view, _, _, cx| {
                                    view.groups_form.confirm_erase = None;
                                    sent_in(shown, GroupCommand::Erase { detail: id }, cx);
                                    cx.notify();
                                })),
                        )
                        .child(
                            design::button(("groups-erase-no", index), "Cancel", cx)
                                .ghost()
                                .xsmall()
                                .on_click(cx.listener(|view, _, _, cx| {
                                    view.groups_form.confirm_erase = None;
                                    cx.notify();
                                })),
                        );
                } else {
                    actions = actions
                        .child(
                            design::button(("groups-withdraw", index), "Stop sharing", cx)
                                .ghost()
                                .xsmall()
                                .on_click(cx.listener(move |_, _, _, cx| {
                                    sent_in(shown, GroupCommand::Withdraw { detail: id }, cx);
                                })),
                        )
                        .child(
                            design::button(("groups-erase", index), "Erase", cx)
                                .ghost()
                                .xsmall()
                                .on_click(cx.listener(move |view, _, _, cx| {
                                    view.groups_form.confirm_erase = Some(id);
                                    cx.notify();
                                })),
                        );
                }
            }
            card = card.child(actions);
        }
        card.into_any_element()
    }

    fn render_file_card(
        &self,
        index: usize,
        file: &SharedFile,
        now: Timestamp,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let shown = self.shown_group();
        let id = file.id;
        let progress = self.groups.file_progress.get(&id).copied();
        let redacted = matches!(file.status, DetailStatus::Redacted);
        let mut meta = format!(
            "File · {} · {} · {}",
            format_bytes(file.manifest.total_bytes),
            file.shared_by,
            format_relative_time(file.shared_at, now)
        );
        if let Some(space) = self.space_caption(&file.space) {
            meta.push_str(" · ");
            meta.push_str(&space);
        }
        let mut card = v_flex()
            .id(("groups-file", index))
            .test_support()
            .w_full()
            .gap(t.space.compact)
            .p(t.space.medium)
            .sovra_surface(Surface::Subtle, cx)
            .child(heading(
                if redacted {
                    "Erased file".to_owned()
                } else {
                    file.manifest.file_name.clone()
                },
                cx,
            ))
            .child(caption(meta, cx));
        if !redacted && !file.caption.trim().is_empty() {
            card = card.child(words(file.caption.clone(), cx));
        }
        if !redacted {
            if let Some(pct) = progress
                && pct < 100
            {
                card = card.child(caption(format!("Downloading… {pct}%"), cx));
            }
            if let Some(saved) = self.groups.saved_files.get(&id) {
                let sentence = saved.sentence();
                card = card.child(
                    div()
                        .id(("groups-file-saved", index))
                        .role(gpui_kit::Role::Status)
                        .aria_label(sentence.clone())
                        .test_support()
                        .w_full()
                        .min_w_0()
                        .child(caption(sentence, cx).w_full().min_w_0().whitespace_normal()),
                );
            }
            let mine = file.person.is_some() && file.person == self.groups.my_person();
            let mut actions = h_flex().flex_wrap().gap(t.space.compact).child(
                design::primary_button(("groups-file-save", index), "Save to Computer…", cx)
                    .xsmall()
                    .on_click(cx.listener(move |_, _, _, cx| {
                        sent_in(
                            shown,
                            GroupCommand::SaveFileLocally {
                                id,
                                target_path: None,
                            },
                            cx,
                        );
                    })),
            );
            if mine || self.groups.can_manage() {
                let file_name = file.manifest.file_name.clone();
                if self.groups_form.confirm_erase == Some(id) {
                    actions = actions
                        .child(caption("Erase from all computers?", cx))
                        .child(
                            design::button(("groups-file-erase-yes", index), "Yes, erase", cx)
                                .xsmall()
                                .danger()
                                .accessibility_label(format!(
                                    "Confirm erasing {file_name} from all computers"
                                ))
                                .on_click(cx.listener(move |view, _, _, cx| {
                                    view.groups_form.confirm_erase = None;
                                    sent_in(shown, GroupCommand::Erase { detail: id }, cx);
                                    cx.notify();
                                })),
                        )
                        .child(
                            design::button(("groups-file-erase-no", index), "Cancel", cx)
                                .ghost()
                                .xsmall()
                                .accessibility_label("Cancel erasing file")
                                .on_click(cx.listener(|view, _, _, cx| {
                                    view.groups_form.confirm_erase = None;
                                    cx.notify();
                                })),
                        );
                } else {
                    actions = actions.child(
                        design::button(("groups-file-erase", index), "Erase", cx)
                            .ghost()
                            .xsmall()
                            .accessibility_label(format!("Erase {file_name}"))
                            .on_click(cx.listener(move |view, _, _, cx| {
                                view.groups_form.confirm_erase = Some(id);
                                cx.notify();
                            })),
                    );
                }
            }
            card = card.child(actions);
        }
        card.into_any_element()
    }

    fn render_artifact_card(
        &self,
        index: usize,
        artifact: &SharedArtifact,
        now: Timestamp,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let shown = self.shown_group();
        let id = artifact.id;
        let saved = self.groups_form.imported_ops.contains(&id);
        let excerpt: String = artifact.content.chars().take(240).collect();
        let meta = format!(
            "{} · {} · {}",
            artifact.kind.label(),
            artifact.shared_by,
            format_relative_time(artifact.shared_at, now)
        );
        let mine = artifact.person.is_some() && artifact.person == self.groups.my_person();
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
                from_group: None,
            },
        };
        v_flex()
            .id(("groups-artifact", index))
            .test_support()
            .w_full()
            .gap(t.space.compact)
            .p(t.space.medium)
            .sovra_surface(Surface::Subtle, cx)
            .child(heading(artifact.title.clone(), cx))
            .child(caption(meta, cx))
            .child(words(excerpt, cx))
            .child(
                h_flex()
                    .flex_wrap()
                    .gap(t.space.compact)
                    .child(
                        design::button(
                            ("groups-artifact-save", index),
                            if saved {
                                "Saved ✓"
                            } else {
                                "Save to My Artifacts"
                            },
                            cx,
                        )
                        .small()
                        .disabled(saved)
                        .on_click(cx.listener(move |view, _, _, cx| {
                            if view.groups_form.imported_ops.contains(&id) {
                                return;
                            }
                            if cx
                                .global::<RuntimeClient>()
                                .0
                                .send(Command::Artifacts(ArtifactCommand::Save(draft.clone())))
                                .is_ok()
                            {
                                view.groups_form.imported_ops.insert(id);
                            }
                            cx.notify();
                        })),
                    )
                    .when(mine || self.groups.can_manage(), |row| {
                        row.child(
                            design::button(("groups-artifact-withdraw", index), "Stop sharing", cx)
                                .ghost()
                                .xsmall()
                                .on_click(cx.listener(move |_, _, _, cx| {
                                    sent_in(shown, GroupCommand::Withdraw { detail: id }, cx);
                                })),
                        )
                    }),
            )
            .into_any_element()
    }

    fn render_live_project_card(
        &self,
        index: usize,
        live: &sovra_core::group::LiveProjectState,
        now: Timestamp,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let group_id = self.groups.group.as_ref().map(|g| g.group);
        let uid = live.project_uid.clone();
        // Another group, or other people in this one, can share the same project.
        let space = live.space;
        let key = group_id.map(|group| (group, space, uid.clone()));
        let latest = live.latest_op;
        let copy = (key.as_ref()).and_then(|key| self.groups_form.joined_projects.get(key));
        let joined = copy == Some(&latest);
        let meta = format!(
            "Live project · {} · {} · {} cards, {} notes, {} files",
            live.shared_by,
            format_relative_time(live.updated_at, now),
            live.cards.len(),
            live.notes.len(),
            live.files.values().filter(|f| f.active).count()
        );
        v_flex()
            .id(("groups-live-project", index))
            .test_support()
            .w_full()
            .gap(t.space.compact)
            .p(t.space.medium)
            .sovra_surface(Surface::Subtle, cx)
            .child(heading(live.name.clone(), cx))
            .child(caption(meta, cx))
            .when(!live.about.trim().is_empty(), |c| {
                c.child(words(live.about.clone(), cx))
            })
            .child(
                h_flex().gap(t.space.compact).child(
                    design::primary_button(
                        ("groups-project-join-live", index),
                        match copy {
                            Some(_) if joined => "Joined ✓",
                            Some(_) => "Update my copy",
                            None => "Join Live Project",
                        },
                        cx,
                    )
                    .small()
                    .disabled(joined || group_id.is_none())
                    .on_click(cx.listener(move |view, _, _, cx| {
                        let Some(key) = key.clone() else { return };
                        if view.groups_form.joined_projects.get(&key) == Some(&latest) {
                            return;
                        }
                        if sent(
                            GroupCommand::JoinLiveProject {
                                group: key.0,
                                space,
                                project_uid: uid.clone(),
                            },
                            cx,
                        ) {
                            view.groups_form.joined_projects.insert(key, latest);
                        }
                        cx.notify();
                    })),
                ),
            )
            .into_any_element()
    }

    fn render_snapshot_project_card(
        &self,
        index: usize,
        artifact: &SharedArtifact,
        now: Timestamp,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let id = artifact.id;
        let joined = self.groups_form.imported_ops.contains(&id);
        let local_id = format!("snap-{}", &id.to_hex()[..16]);
        let name = artifact.title.clone();
        let by = artifact.shared_by.clone();
        let text = artifact.content.to_string();
        let version = id.to_hex();
        let from = (self.groups.group.as_ref()).map(|group| (group.group, artifact.space));
        v_flex()
            .id(("groups-snapshot-project", index))
            .test_support()
            .w_full()
            .gap(t.space.compact)
            .p(t.space.medium)
            .sovra_surface(Surface::Subtle, cx)
            .child(heading(name.clone(), cx))
            .child(caption(
                format!(
                    "Project snapshot · {} · {}",
                    by,
                    format_relative_time(artifact.shared_at, now)
                ),
                cx,
            ))
            .child(
                design::button(
                    ("groups-project-join-snap", index),
                    if joined {
                        "Joined ✓"
                    } else {
                        "Add to my projects"
                    },
                    cx,
                )
                .small()
                .disabled(joined || from.is_none())
                .on_click(cx.listener(move |view, _, _, cx| {
                    let Some(from) = from else { return };
                    if view.groups_form.imported_ops.contains(&id) {
                        return;
                    }
                    let cmd = Command::Projects(sovra_core::projects::ProjectCommand::Join {
                        id: local_id.clone(),
                        name: name.clone(),
                        by: by.clone(),
                        from,
                        shared: version.clone(),
                        text: text.clone(),
                    });
                    if cx.global::<RuntimeClient>().0.send(cmd).is_ok() {
                        view.groups_form.imported_ops.insert(id);
                    }
                    cx.notify();
                })),
            )
            .into_any_element()
    }

    fn render_template_card(
        &self,
        index: usize,
        shared: &SharedTemplate,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let shown = self.shown_group();
        let id = shared.id;
        let added = self.groups_form.imported_ops.contains(&id);
        let (title, kind, label, added_label) = match &shared.template {
            sovra_core::group::Template::Helper {
                icon, name, role, ..
            } => (
                format!("{icon} {name}"),
                format!("Helper · {role}"),
                "Add to Team",
                "Added ✓",
            ),
            sovra_core::group::Template::Schedule { name, cadence, .. } => (
                name.clone(),
                format!("Schedule · {cadence}"),
                "Add to Schedules",
                "Added ✓",
            ),
            sovra_core::group::Template::Skill { name, .. } => {
                (name.clone(), "Skill".to_owned(), "Add to Skills", "Added ✓")
            }
        };
        let mine = shared.person.is_some() && shared.person == self.groups.my_person();
        v_flex()
            .id(("groups-template", index))
            .test_support()
            .w_full()
            .gap(t.space.compact)
            .p(t.space.medium)
            .sovra_surface(Surface::Subtle, cx)
            .child(heading(title, cx))
            .child(caption(
                format!("{kind} · shared by {}", shared.shared_by),
                cx,
            ))
            .child(
                div()
                    .id(("groups-template-words", index))
                    .test_support()
                    .whitespace_normal()
                    .sovra_text(TextRole::Caption, cx)
                    .child(shared.template.body().to_owned()),
            )
            .child(
                h_flex()
                    .flex_wrap()
                    .gap(t.space.compact)
                    .child(
                        design::button(
                            ("groups-template-use", index),
                            if added { added_label } else { label },
                            cx,
                        )
                        .small()
                        .disabled(added)
                        .on_click(cx.listener(move |view, _, _, cx| {
                            if view.groups_form.imported_ops.contains(&id) {
                                return;
                            }
                            if view.use_shared_template(id, cx) {
                                view.groups_form.imported_ops.insert(id);
                            }
                            cx.notify();
                        })),
                    )
                    .when(mine || self.groups.can_manage(), |row| {
                        row.child(
                            design::button(("groups-template-withdraw", index), "Stop sharing", cx)
                                .ghost()
                                .xsmall()
                                .on_click(cx.listener(move |_, _, _, cx| {
                                    sent_in(shown, GroupCommand::Withdraw { detail: id }, cx);
                                })),
                        )
                    }),
            )
            .into_any_element()
    }

    fn render_generic_card(
        index: usize,
        title: &str,
        preview: &str,
        shared_by: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        v_flex()
            .id(("groups-generic", index))
            .test_support()
            .w_full()
            .gap(t.space.hair)
            .p(t.space.medium)
            .sovra_surface(Surface::Subtle, cx)
            .child(heading(title.to_owned(), cx))
            .child(caption(format!("Shared by {shared_by}"), cx))
            .child(words(preview.to_owned(), cx))
            .into_any_element()
    }

    fn use_shared_template(&self, id: OpHash, cx: &mut Context<Self>) -> bool {
        let Some(shared) = self.groups.templates.iter().find(|s| s.id == id) else {
            return false;
        };
        let command = match shared.template.clone() {
            sovra_core::group::Template::Helper {
                name,
                icon,
                role,
                tagline,
                instructions,
                expertise,
                personality,
            } => Command::Teams(sovra_core::teams::TeamCommand::SaveMember(
                sovra_core::teams::TeamMember {
                    id: shared.helper_id(),
                    name,
                    icon,
                    role,
                    tagline,
                    instructions,
                    expertise,
                    conductor: false,
                    active: true,
                    builtin: false,
                    personality,
                },
            )),
            sovra_core::group::Template::Schedule {
                name,
                cadence,
                prompt,
            } => Command::Schedule(sovra_core::ScheduleCommand::Create {
                name,
                cadence,
                prompt,
                send: None,
            }),
            sovra_core::group::Template::Skill {
                name,
                description,
                instructions,
            } => Command::Skills(sovra_core::skills::SkillCommand::Save(Box::new(
                shared_skill(shared.helper_id(), name, description, instructions),
            ))),
        };
        cx.global::<RuntimeClient>().0.send(command).is_ok()
    }
}

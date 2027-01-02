//! A project copy belongs to the exact group and version a person reviews.
//! The Groups page can stay on a different group for the whole exchange.
use std::collections::BTreeSet;

use gpui_kit::component::{
    Disableable as _, Selectable as _, button::ButtonVariants as _, checkbox::Checkbox, h_flex,
    v_flex,
};
use gpui_kit::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, div,
};
use sovra_core::{
    Command,
    chat_group::{FromGroup, ShareTo, Who},
    group::{GroupCommand, GroupEvent, GroupId, OpHash, PersonId, Space},
    projects::{
        NotFor, Project, ProjectAudience, ProjectCommand, ProjectGroup, ProjectPublication,
        my_shared,
    },
};

use super::{Panel, PendingDelete, ProjectsView, Shown, caption, parts, section_title};
use crate::{RuntimeClient, design};

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Target {
    group: ProjectAudience,
    label: String,
    pub(super) mine: Option<(OpHash, Space)>,
}

impl Target {
    pub(super) fn of(group: &ProjectGroup, groups: &[ProjectGroup], project: Option<&str>) -> Self {
        let mine = project.and_then(|id| my_shared(id, &group.me, &group.projects));
        Self {
            group: group.audience.clone(),
            label: group_label(group, groups),
            mine: mine.map(|item| (item.id, item.space)),
        }
    }

    fn recipient(&self, person: Option<PersonId>) -> Space {
        self.mine.map_or_else(
            || person.map_or(Space::Group, |id| Space::pair(self.group.person, id)),
            |(_, space)| space,
        )
    }

    /// The people who get the copy. `None` when the one it was for has left.
    fn to(&self, with: Option<PersonId>) -> Option<ShareTo> {
        let who = Who::of(self.recipient(with), &self.group.person)?;
        Some(ShareTo {
            group: self.group.id,
            who,
        })
    }

    /// Why the people who get the copy may not have seen what something with these marks
    /// was written with.
    fn have_not_seen(
        &self,
        with: Option<PersonId>,
        marks: &[FromGroup],
        groups: &[Self],
    ) -> Option<String> {
        let to = self.to(with)?;
        let name = match to.who {
            Who::Person(person) => self.member_label(person, self.group.person_name(person)?),
            Who::Everyone | Who::Circle(_) => self.label.clone(),
        };
        let named = || groups.iter().map(|known| (known.group.id, &*known.label));
        (marks.iter()).find_map(|from| to.have_not_seen(Some(*from), &name, named()))
    }

    fn member_label(&self, person: PersonId, name: &str) -> String {
        if self
            .group
            .others
            .iter()
            .any(|(id, other)| *id != person && other == name)
        {
            format!("{name} · {}", &person.to_hex()[..6])
        } else {
            name.to_owned()
        }
    }

    fn who(&self, space: Space) -> Option<String> {
        if space == Space::Group {
            return Some(format!("Everyone in {}", self.label));
        }
        let person = space.other(&self.group.person)?;
        let name = self.member_label(person, self.group.person_name(person)?);
        Some(format!("Just you and {name} in {}", self.label))
    }
}

pub(super) fn group_label(group: &ProjectGroup, groups: &[ProjectGroup]) -> String {
    let audience = &group.audience;
    if groups
        .iter()
        .any(|g| g.audience.id != audience.id && g.audience.name == audience.name)
    {
        format!("{} · {}", audience.name, &audience.id.to_hex()[..6])
    } else {
        audience.name.clone()
    }
}

#[derive(Default)]
pub(super) struct Draft {
    target: Option<Target>,
    with: Option<PersonId>,
    saved: bool,
    board: bool,
    chats: BTreeSet<String>,
    /// Chats and saved work ticked although these people may not have seen what they
    /// were written with. Others can have seen it, so choosing others unticks them.
    anyway: BTreeSet<String>,
    revision: Option<u64>,
    page: usize,
}

pub(super) struct Pending {
    group: GroupId,
    id: String,
    receipt: String,
}

impl ProjectsView {
    pub(crate) fn group_event(&mut self, event: &GroupEvent, cx: &mut Context<Self>) {
        let Some(pending) = &self.sharing else {
            cx.notify();
            return;
        };
        let result = match event {
            GroupEvent::ProjectResult { group, id, result }
                if *group == pending.group && *id == pending.id =>
            {
                result.as_ref().map(|()| pending.receipt.clone())
            }
            GroupEvent::Unavailable(reason) => Err(reason),
            _ => {
                cx.notify();
                return;
            }
        };
        let here = self.panel == Panel::Share && self.seen.as_ref() == Some(&pending.id);
        self.sharing = None;
        if result.is_ok() && here {
            self.go(Panel::Closed, cx);
        }
        let message = result
            .unwrap_or_else(|reason| format!("Couldn't finish sharing. {}", reason.message()));
        if let Some(shell) = self.shell.upgrade() {
            // The shell is still applying this group event.
            cx.defer(move |cx| {
                shell.update(cx, |shell, cx| {
                    shell.state.projects.notice = Some(message);
                    shell.refresh(cx);
                });
            });
        }
        cx.notify();
    }

    pub(super) fn review_share(&mut self, id: &str, name: &str, cx: &mut Context<Self>) {
        self.shared_from = Panel::Closed;
        self.go(Panel::Share, cx);
        self.reset_share(cx);
        if name.is_empty() {
            return;
        }
        let Some(shell) = self.shell.upgrade() else {
            return;
        };
        let groups = &shell.read(cx).groups(cx).project_groups;
        let name = name.to_lowercase();
        let mut matched = groups
            .iter()
            .filter(|group| group.audience.name.to_lowercase() == name);
        let target = matched
            .next()
            .filter(|_| matched.next().is_none())
            .map(|group| Target::of(group, groups, Some(id)));
        match target {
            Some(group) if group.group.can_share => self.share.target = Some(group),
            Some(_) => self.say(
                "That group is read only. Choose another group or ask an admin to let you share."
                    .into(),
                cx,
            ),
            None => self.say(
                "I couldn’t find just one group with that name. Choose a group to continue.".into(),
                cx,
            ),
        }
    }

    /// Starts the one-time copy for `group`, chosen before this page was opened.
    pub(crate) fn copy_for_group(&mut self, id: &str, group: GroupId, cx: &mut Context<Self>) {
        self.shared_from = Panel::Closed;
        self.go(Panel::Share, cx);
        self.reset_share(cx);
        if let Some(shell) = self.shell.upgrade() {
            let groups = &shell.read(cx).groups(cx).project_groups;
            self.share.target = (groups.iter())
                .find(|known| known.audience.id == group && known.audience.can_share)
                .map(|known| Target::of(known, groups, Some(id)));
        }
        cx.notify();
    }

    pub(super) fn reset_share(&mut self, cx: &mut Context<Self>) {
        self.share = Draft::default();
        self.forget_preview(cx);
    }

    fn forget_preview(&mut self, cx: &mut Context<Self>) {
        self.share.revision = None;
        self.share.page = 0;
        if let Some(shell) = self.shell.upgrade() {
            shell.update(cx, |shell, _| {
                let state = &mut shell.state.projects;
                state.share_request = state.share_request.wrapping_add(1);
                state.share = None;
                state.preparing_share = false;
                state.notice = None;
            });
        }
        cx.notify();
    }

    fn prepare(&mut self, cx: &mut Context<Self>) {
        self.forget_preview(cx);
        let (Some(shell), Some(target)) = (self.shell.upgrade(), self.share.target.as_ref()) else {
            return;
        };
        let workspace = &shell.read(cx).state;
        let state = &workspace.projects;
        let (Some(project), Some(to)) = (state.opened(), target.to(self.share.with)) else {
            return;
        };
        self.share.revision = Some(project.revision);
        // One ticked for other people can stand apart by now, without a tick.
        let have_seen = |chat: &&String| {
            (workspace.from_groups_in(chat).into_iter()).all(|from| to.have_seen(Some(from)))
        };
        let command = ProjectCommand::PrepareShare {
            request: state.share_request,
            id: project.id.clone(),
            person: target.group.you.clone(),
            to,
            saved: self.share.saved,
            board: self.share.board,
            chats: (self.share.chats.iter().filter(have_seen))
                .cloned()
                .collect(),
            anyway: self.share.anyway.clone(),
        };
        if cx
            .global::<RuntimeClient>()
            .0
            .send(Command::Projects(command))
            .is_err()
        {
            self.say("Couldn't prepare the copy. Try again.".into(), cx);
        } else {
            shell.update(cx, |shell, _| shell.state.projects.preparing_share = true);
        }
    }

    fn copy_goes_to(&mut self, with: Option<PersonId>, cx: &mut Context<Self>) {
        if self.share.with != with {
            self.share.anyway.clear();
        }
        self.share.with = with;
        self.forget_preview(cx);
    }

    fn publish(&mut self, stop: bool, cx: &mut Context<Self>) {
        if self.sharing.is_some() || self.panel != Panel::Share {
            return;
        }
        let (Some(shell), Some(target)) = (self.shell.upgrade(), self.share.target.as_ref()) else {
            return;
        };
        let shell = shell.read(cx);
        let state = &shell.state.projects;
        let Some(project) = state.opened().filter(|p| Some(&p.id) == self.seen.as_ref()) else {
            return;
        };
        let groups = &shell.groups(cx).project_groups;
        if !groups
            .iter()
            .any(|g| Target::of(g, groups, Some(&project.id)) == *target)
        {
            self.reset_share(cx);
            self.say("Check the group again before sharing.".into(), cx);
            return;
        }
        let space = target.recipient(self.share.with);
        let (text, receipt) = if stop {
            if target.mine.is_none() {
                return;
            }
            (
                None,
                format!(
                    "Stopped sharing {} with {}. Copies people kept are still theirs.",
                    project.name, target.label
                ),
            )
        } else {
            let Some((_, text)) = state.share.as_ref().filter(|(id, _)| {
                *id == project.id && self.share.revision == Some(project.revision)
            }) else {
                return;
            };
            let Some(who) = target.who(space) else { return };
            (
                Some(text.clone()),
                format!(
                    "Shared {}. {who} can get this copy when connected.",
                    project.name
                ),
            )
        };
        let command = GroupCommand::Project(Box::new(ProjectPublication {
            audience: target.group.clone(),
            id: project.id.clone(),
            title: project.name.clone(),
            previous: target.mine.map(|(id, _)| id),
            space,
            text,
        }));
        if cx
            .global::<RuntimeClient>()
            .0
            .send(Command::Group(command))
            .is_ok()
        {
            self.sharing = Some(Pending {
                group: target.group.id,
                id: project.id.clone(),
                receipt,
            });
        } else {
            self.say("Couldn't send the copy. Try again.".into(), cx);
        }
        cx.notify();
    }

    /// The ticks for saved work and chats, all off at first. What the chosen people may
    /// not have seen the words of stands apart: the reason, and then a tick for each.
    fn chats_and_saved(
        &self,
        shown: &Shown,
        project: &Project,
        target: &Target,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut apart: Vec<(String, Vec<(&str, String)>)> = Vec::new();
        let mut stands_apart = |marks: &[FromGroup], id, label: String| {
            let Some(why) = target.have_not_seen(self.share.with, marks, &shown.groups) else {
                return false;
            };
            match apart.iter_mut().find(|(known, _)| *known == why) {
                Some((_, things)) => things.push((id, label)),
                None => apart.push((why, vec![(id, label)])),
            }
            true
        };
        let saved = (shown.saved.iter())
            .filter(|saved| project.chats.contains(&saved.session_id))
            .filter(|saved| {
                let label = format!("Saved work: {}", saved.title);
                !stands_apart(saved.from.as_slice(), &saved.id, label)
            })
            .count();
        let chats: Vec<_> = (shown.chats_of(project).into_iter())
            .filter(|chat| !stands_apart(&chat.from, &chat.id, format!("Chat: {}", chat.title)))
            .collect();

        let mut parts = Vec::new();
        if saved > 0 {
            parts.push(
                Checkbox::new("project-share-saved")
                    .cursor_pointer()
                    .label(format!("Saved work ({saved})"))
                    .checked(self.share.saved)
                    .on_click(cx.listener(|view, on: &bool, _, cx| {
                        view.share.saved = *on;
                        view.forget_preview(cx);
                    }))
                    .into_any_element(),
            );
        }
        if !chats.is_empty() {
            parts.push(caption(
                "project-share-chats-help",
                "Choose any chats they may read.",
                cx,
            ));
        }
        for (index, chat) in chats.into_iter().enumerate() {
            let session = chat.id.clone();
            parts.push(
                Checkbox::new(("project-share-chat", index))
                    .cursor_pointer()
                    .label(chat.title.clone())
                    .checked(self.share.chats.contains(&chat.id))
                    .on_click(cx.listener(move |view, on: &bool, _, cx| {
                        if *on {
                            view.share.chats.insert(session.clone());
                        } else {
                            view.share.chats.remove(&session);
                        }
                        view.forget_preview(cx);
                    }))
                    .into_any_element(),
            );
        }
        let mut ticks = 0_usize;
        for (reason, (why, things)) in apart.into_iter().enumerate() {
            let words = format!("These were {why} Tick the ones you want to send anyway.");
            parts.push(caption(("project-share-not-seen", reason), words, cx));
            for (id, label) in things {
                let id = id.to_owned();
                parts.push(
                    Checkbox::new(("project-share-anyway", ticks))
                        .cursor_pointer()
                        .label(label)
                        .checked(self.share.anyway.contains(&id))
                        .on_click(cx.listener(move |view, on: &bool, _, cx| {
                            if *on {
                                view.share.anyway.insert(id.clone());
                            } else {
                                view.share.anyway.remove(&id);
                            }
                            view.forget_preview(cx);
                        }))
                        .into_any_element(),
                );
                ticks += 1;
            }
        }
        parts
    }

    pub(super) fn share_panel(
        &self,
        shown: &Shown,
        project: &Project,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let mut panel = v_flex()
            .id("project-share-panel")
            .test_support()
            .w_full()
            .min_w_0()
            .gap(t.space.medium)
            .child(parts::panel_head(
                Self::back(cx),
                "project-share-title",
                "Share this project",
                Vec::new(),
                cx,
            ));
        if self.sharing.is_some() {
            return panel
                .child(caption(
                    "project-share-working",
                    "Saving the change to the group…",
                    cx,
                ))
                .into_any_element();
        }
        let cancel = design::in_sight(
            design::calm_button("project-share-cancel", "Cancel", cx)
                .accessibility_label("Cancel sharing this project")
                .on_click(cx.listener(|view, _, _, cx| {
                    view.reset_share(cx);
                    view.go(Panel::Closed, cx);
                })),
        );
        if shown.groups.is_empty() {
            let message = self
                .shell
                .upgrade()
                .and_then(|s| {
                    s.read(cx)
                        .groups(cx)
                        .unavailable
                        .as_ref()
                        .map(|reason| reason.message().to_owned())
                })
                .unwrap_or_else(|| "Start or join a group first, then come back here.".to_owned());
            return panel
                .child(caption("project-share-no-group", message, cx))
                .child(
                    h_flex()
                        .flex_wrap()
                        .gap(t.space.small)
                        .child(design::in_sight(
                            design::action_button("project-share-groups", "Open Groups", cx)
                                .on_click(cx.listener(|view, _, _, cx| {
                                    let _ = view.shell.update(cx, |shell, cx| {
                                        shell.select_tab(sovra_core::NavTab::Groups, cx);
                                    });
                                })),
                        ))
                        .child(cancel),
                )
                .into_any_element();
        }
        let target = self
            .share
            .target
            .as_ref()
            .filter(|target| shown.groups.contains(target));
        let Some(target) = target else {
            panel = panel.child(section_title("project-share-choose", "Choose a group", cx));
            if self.share.target.is_some() {
                panel = panel.child(caption(
                    "project-share-changed",
                    "The group or shared copy changed. Choose again to review it.",
                    cx,
                ));
            }
            for (index, choice) in shown.groups.iter().enumerate() {
                let group = &choice.group;
                let count = group.others.len() + 1;
                let name = &choice.label;
                let status = if !group.can_share {
                    " · Read only"
                } else if choice.mine.is_some() {
                    " · Already shared"
                } else {
                    ""
                };
                let label = format!(
                    "{name} · {count} {} · as {}{status}",
                    if count == 1 { "person" } else { "people" },
                    group.you
                );
                let choice = choice.clone();
                panel = panel.child(
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .flex_wrap()
                        .items_center()
                        .gap(t.space.small)
                        .child(div().flex_1().min_w_0().child(design::paragraph(label)))
                        .child(design::in_sight(
                            design::calm_button(("project-share-group", index), "Choose", cx)
                                .accessibility_label(format!("Choose group {name}{status}"))
                                .disabled(!group.can_share)
                                .on_click(cx.listener(move |view, _, _, cx| {
                                    view.reset_share(cx);
                                    view.share.target = Some(choice.clone());
                                })),
                        )),
                );
            }
            if shown.groups.iter().any(|g| !g.group.can_share) {
                panel = panel.child(caption(
                    "project-share-role",
                    "For a read-only group, ask an admin to let you share.",
                    cx,
                ));
            }
            return panel.child(h_flex().child(cancel)).into_any_element();
        };
        let group = &target.group;
        let who = target.who(target.recipient(self.share.with));
        let updating = target.mine.is_some();
        let reviewing = shown.share_text.is_some() && self.share.revision == Some(project.revision);
        let audience = who.as_deref().unwrap_or("Someone who left the group");
        let prefix = if reviewing {
            "Goes to"
        } else if updating {
            "Shared with"
        } else {
            "Share with"
        };
        panel = panel
            .child(caption(
                "project-share-audience",
                format!("{prefix}: {audience}"),
                cx,
            ))
            .child(
                h_flex()
                    .flex_wrap()
                    .gap(t.space.small)
                    .child(design::in_sight(
                        design::calm_button("project-share-another", "Change group", cx)
                            .on_click(cx.listener(|view, _, _, cx| view.reset_share(cx))),
                    ))
                    .child(cancel),
            );
        // Sent by hand, it may hold what people in the other group wrote.
        if let Some(why) = project.not_for(group.id) {
            let words = match why {
                NotFor::For(other) => {
                    let known = shown.groups.iter().find(|known| known.group.id == other);
                    format!(
                        "This project is for {}. People there may have written parts of it, so \
                         read the copy through before you send it.",
                        known.map_or("another group", |known| known.label.as_str())
                    )
                }
                NotFor::Unknown | NotFor::TwoGroups => {
                    "People in another group may have written parts of this project, so read \
                     the copy through before you send it."
                        .to_owned()
                }
            };
            panel = panel.child(caption("project-share-other-group", words, cx));
        }
        if shown.preparing_share {
            return panel
                .child(caption(
                    "project-share-preparing",
                    "Preparing the copy…",
                    cx,
                ))
                .into_any_element();
        }
        if reviewing && let Some(text) = &shown.share_text {
            return panel
                .child(self.preview(text, updating, cx))
                .into_any_element();
        }
        if !updating && !group.others.is_empty() {
            panel =
                panel.child(
                    h_flex()
                        .flex_wrap()
                        .gap(t.space.small)
                        .child(design::in_sight(
                            design::button("project-share-everyone", "Everyone", cx)
                                .ghost()
                                .selected(self.share.with.is_none())
                                .toggled(self.share.with.is_none())
                                .on_click(cx.listener(|view, _, _, cx| {
                                    view.copy_goes_to(None, cx);
                                })),
                        ))
                        .children(group.others.iter().enumerate().map(
                            |(index, (person, name))| {
                                let person = *person;
                                let chosen = self.share.with == Some(person);
                                let name = target.member_label(person, name);
                                design::in_sight(
                                    design::button(
                                        ("project-share-person", index),
                                        format!("Just {name}"),
                                        cx,
                                    )
                                    .ghost()
                                    .selected(chosen)
                                    .toggled(chosen)
                                    .on_click(cx.listener(
                                        move |view, _, _, cx| {
                                            view.copy_goes_to(Some(person), cx);
                                        },
                                    )),
                                )
                            },
                        )),
                );
        }
        panel = panel.child(caption(
            "project-share-help",
            "The copy includes instructions, your active notes and the names of active files and folders. Files, coding links and anything switched off stay here. Check the text for private details.",
            cx,
        ));
        let cards = project.active_card_count();
        if cards > 0 {
            panel = panel.child(
                Checkbox::new("project-share-board")
                    .cursor_pointer()
                    .label(format!("Tasks as text ({cards})"))
                    .checked(self.share.board)
                    .on_click(cx.listener(|view, on: &bool, _, cx| {
                        view.share.board = *on;
                        view.forget_preview(cx);
                    })),
            );
        }
        panel = panel.children(self.chats_and_saved(shown, project, target, cx));
        panel
            .child(
                h_flex()
                    .flex_wrap()
                    .gap(t.space.small)
                    .child(design::in_sight(design::resting(
                        design::action_button("project-share-prepare", "See what they get", cx)
                            .on_click(cx.listener(|view, _, _, cx| view.prepare(cx))),
                        who.is_none(),
                        cx,
                    )))
                    .children(target.mine.map(|(previous, _)| {
                        let key = PendingDelete::project(&format!(
                            "share:{}:{}:{}",
                            project.id,
                            group.id.to_hex(),
                            previous.to_hex()
                        ));
                        let armed = PendingDelete::is(cx, &key);
                        let stop = design::button(
                            "project-share-stop",
                            if armed {
                                "Stop sharing?"
                            } else {
                                "Stop sharing"
                            },
                            cx,
                        )
                        .ghost()
                        .text_color(t.board.failed)
                        .tooltip("Their Sovra stops using it. Copies they made are theirs.")
                        .on_click(cx.listener(move |view, _, _, cx| {
                            let sure = view.shell.upgrade().is_some_and(|shell| {
                                shell.update(cx, |shell, cx| shell.confirm_delete(key.clone(), cx))
                            });
                            if sure {
                                view.publish(true, cx);
                            }
                            cx.notify();
                        }));
                        design::in_sight(stop)
                    })),
            )
            .into_any_element()
    }

    fn preview(&self, text: &str, updating: bool, cx: &mut Context<Self>) -> AnyElement {
        // Never render Markdown here. A hidden link or heading is part of the
        // exact bytes being disclosed. Bound the work on each frame instead.
        let t = design::tokens(cx);
        let pages = pages(text);
        let page = self.share.page.min(pages.len() - 1);
        let count = pages.len();
        let warning = "Recipients can keep a copy and ask their AI about it. A copy for everyone also reaches future readers of the group.";
        let body = div()
            .id(("project-share-page", page))
            .w_full()
            .min_w_0()
            .max_h(t.layout.composer_menu_max_height)
            .overflow_y_scroll()
            .p(t.space.medium)
            .rounded(t.radius.card)
            .bg(t.board.surface)
            .child(caption("project-share-preview", pages[page].to_owned(), cx));
        let navigation = (count > 1).then(|| {
            h_flex()
                .flex_wrap()
                .gap(t.space.small)
                .child(design::in_sight(
                    design::calm_button("project-share-prev", "Previous", cx)
                        .disabled(page == 0)
                        .on_click(cx.listener(|view, _, _, cx| {
                            view.share.page = view.share.page.saturating_sub(1);
                            cx.notify();
                        })),
                ))
                .child(caption(
                    "project-share-page-number",
                    format!("Page {} of {count}", page + 1),
                    cx,
                ))
                .child(design::in_sight(
                    design::calm_button("project-share-next", "Next", cx)
                        .disabled(page + 1 >= count)
                        .on_click(cx.listener(move |view, _, _, cx| {
                            view.share.page = (page + 1).min(count - 1);
                            cx.notify();
                        })),
                ))
        });
        let confirm = if updating {
            "Share this version"
        } else {
            "Share this copy"
        };
        v_flex()
            .w_full()
            .min_w_0()
            .gap(t.space.small)
            .child(section_title(
                "project-share-preview-title",
                "This is exactly what they get",
                cx,
            ))
            .child(caption("project-share-warning", warning, cx))
            .child(body)
            .children(navigation)
            .child(
                h_flex()
                    .flex_wrap()
                    .gap(t.space.small)
                    .child(design::in_sight(
                        design::action_button("project-share-send", confirm, cx)
                            .on_click(cx.listener(|view, _, _, cx| view.publish(false, cx))),
                    ))
                    .child(design::in_sight(
                        design::calm_button("project-share-back", "Change what's in it", cx)
                            .on_click(cx.listener(|view, _, _, cx| view.forget_preview(cx))),
                    )),
            )
            .into_any_element()
    }
}

fn pages(mut text: &str) -> Vec<&str> {
    const LIMIT: usize = 6_000;
    let mut pages = Vec::new();
    while text.len() > LIMIT {
        let end = text.floor_char_boundary(LIMIT);
        pages.push(&text[..end]);
        text = &text[end..];
    }
    pages.push(text);
    pages
}

#[test]
fn every_byte_is_available_to_review_even_across_a_multibyte_page_break() {
    let text = format!(
        "{}🌱[name](hidden text){}",
        "a".repeat(5999),
        "🌱".repeat(10000)
    );
    let preview = pages(&text);
    assert_eq!(preview.concat(), text);
    assert!(preview.iter().all(|part| part.len() <= 6000));
}

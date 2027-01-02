//! Tab 2 — **People**: pending invites, compact member rows with Role dropdown,
//! expandable computer lists, and a visual Circles manager using member checkboxes.

use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Selectable as _, Sizable as _, button::ButtonVariants as _,
    checkbox::Checkbox, h_flex, input::Input, v_flex,
};
use gpui_kit::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, div,
    prelude::FluentBuilder as _,
};
use sovra_core::Timestamp;
use sovra_core::group::{
    GroupCommand, ONLINE_WINDOW_MS, ROLE_CHOICES, Role, removal_warning, role_explained, role_name,
    time_left_label,
};
use sovra_core::swarm::department::DepartmentId;

use crate::design::{self, SovraStyled as _, Surface};
use crate::model_connection_editor::field;
use crate::models_view::{ModelsView, caption};

use super::{InviteMode, InviteTarget, heading, now_millis, sent_in, status_dot, value, words};

impl ModelsView {
    pub(super) fn render_people_tab(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let shown = self.shown_group();
        let Some(group) = self.groups.group.as_ref() else {
            return div().into_any_element();
        };
        let manage = self.groups.can_manage();
        let me = self.groups.this_computer;
        let my_person = self.groups.my_person();
        let now = Timestamp(now_millis());

        let mut root = v_flex()
            .id("groups-roster")
            .test_support()
            .w_full()
            .min_w_0()
            .gap(t.space.medium);

        // Pending invites banner
        if !self.groups.pending_invites.is_empty() {
            let mut banner = v_flex()
                .id("groups-invites")
                .test_support()
                .w_full()
                .gap(t.space.compact)
                .p(t.space.compact)
                .sovra_surface(Surface::Subtle, cx)
                .child(heading("Pending invites", cx));
            for (index, invite) in self.groups.pending_invites.iter().enumerate() {
                let id = invite.id;
                let who = invite.who();
                let line = format!(
                    "{who} · expires in {}",
                    time_left_label(invite.expires_at, now)
                );
                let target_label = format!("Link for {who}");
                banner = banner.child(
                    h_flex()
                        .id(("groups-pending-invite", index))
                        .test_support()
                        .w_full()
                        .flex_wrap()
                        .items_center()
                        .gap(t.space.small)
                        .child(caption(line, cx).flex_1().min_w_0().whitespace_normal())
                        .child(
                            design::button(("groups-pending-invite-show", index), "Copy link", cx)
                                .xsmall()
                                .accessibility_label(format!("Copy invite link for {who}"))
                                .on_click(cx.listener(move |view, _, _, cx| {
                                    view.groups_form.invite_mode = InviteMode::LinkAndQr;
                                    view.create_and_copy_invite(
                                        GroupCommand::ShowInvite { id },
                                        InviteTarget {
                                            mode: InviteMode::LinkAndQr,
                                            label: target_label.clone(),
                                        },
                                        cx,
                                    );
                                })),
                        )
                        .child(
                            design::button(("groups-pending-invite-cancel", index), "Cancel", cx)
                                .xsmall()
                                .ghost()
                                .accessibility_label(format!("Cancel invite for {who}"))
                                .on_click(cx.listener(move |_, _, _, cx| {
                                    sent_in(shown, GroupCommand::CancelInvite { id }, cx);
                                })),
                        ),
                );
            }
            root = root.child(banner);
        }

        // Search filter when there are more than a handful of members
        if group.people.len() > 6 {
            root = root.child(
                Input::new(&self.groups_form.find_person)
                    .id("groups-find-person")
                    .aria_label("Find a person"),
            );
        }
        let needle = value(&self.groups_form.find_person, cx).to_lowercase();
        let matched_count = group
            .people
            .values()
            .filter(|m| needle.is_empty() || m.name.to_lowercase().contains(&needle))
            .count();
        if !needle.is_empty() {
            root = root.child(
                caption(
                    format!("Showing {matched_count} of {}", group.people.len()),
                    cx,
                )
                .id("groups-find-person-count")
                .test_support(),
            );
        }

        // Member list
        let mut members_box = v_flex().w_full().gap(t.space.small);
        for (index, (person_id, member)) in group.people.iter().enumerate() {
            if !needle.is_empty() && !member.name.to_lowercase().contains(&needle) {
                continue;
            }
            let pid = *person_id;
            let is_me = my_person == Some(pid);
            let is_solo = group.people.len() == 1;
            let auto_expand_solo =
                is_solo && is_me && self.groups_form.collapsed_solo_me != Some(pid);
            let expanded = self.groups_form.expanded_person == Some(pid) || auto_expand_solo;
            let dropdown_open = self.groups_form.role_dropdown_for == Some(pid);
            let any_online = member.devices.keys().any(|device| {
                Some(*device) == me
                    || self.groups.last_seen.get(device).is_some_and(|at| {
                        now.millis().saturating_sub(at.millis()) < ONLINE_WINDOW_MS
                    })
            });
            let remove_key = format!("person:{}", pid.to_hex());
            let confirming_remove = self.groups_form.confirm_remove.as_deref() == Some(&remove_key);
            let computer_count = member.devices.len();
            let sub = format!(
                "{computer_count} {}",
                if computer_count == 1 {
                    "computer"
                } else {
                    "computers"
                }
            );

            let mut row = v_flex()
                .id(("groups-person", index))
                .test_support()
                .w_full()
                .gap(t.space.compact)
                .p(t.space.compact)
                .sovra_surface(Surface::Subtle, cx)
                .child(
                    h_flex()
                        .id(("groups-person-header", index))
                        .test_support()
                        .role(gpui_kit::Role::Note)
                        .aria_label(format!(
                            "{} · {}",
                            if is_me {
                                format!("{} (You)", member.name)
                            } else {
                                member.name.clone()
                            },
                            role_name(member.role)
                        ))
                        .w_full()
                        .flex_wrap()
                        .items_center()
                        .gap(t.space.small)
                        .child(status_dot(
                            if any_online {
                                cx.theme().success
                            } else {
                                t.text_secondary
                            },
                            cx,
                        ))
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .child(heading(
                                    if is_me {
                                        format!("{} (You)", member.name)
                                    } else {
                                        member.name.clone()
                                    },
                                    cx,
                                ))
                                .child(caption(sub, cx)),
                        )
                        .child(if manage {
                            design::button(
                                ("groups-role-menu", index),
                                format!("{} ▾", role_name(member.role)),
                                cx,
                            )
                            .small()
                            .accessibility_label(format!(
                                "Change role for {} (currently {})",
                                member.name,
                                role_name(member.role)
                            ))
                            .on_click(cx.listener(move |view, _, _, cx| {
                                view.groups_form.role_dropdown_for =
                                    if view.groups_form.role_dropdown_for == Some(pid) {
                                        None
                                    } else {
                                        Some(pid)
                                    };
                                cx.notify();
                            }))
                            .into_any_element()
                        } else {
                            caption(role_name(member.role), cx).into_any_element()
                        })
                        .child(
                            design::button(
                                ("groups-expand-devices", index),
                                if expanded { "Hide" } else { "Devices" },
                                cx,
                            )
                            .ghost()
                            .xsmall()
                            .accessibility_label(if expanded {
                                format!("Hide devices for {}", member.name)
                            } else {
                                format!("Show devices for {}", member.name)
                            })
                            .on_click(cx.listener(
                                move |view, _, _, cx| {
                                    if is_solo && is_me {
                                        if expanded {
                                            view.groups_form.expanded_person = None;
                                            view.groups_form.collapsed_solo_me = Some(pid);
                                        } else {
                                            view.groups_form.collapsed_solo_me = None;
                                            view.groups_form.expanded_person = Some(pid);
                                        }
                                    } else {
                                        view.groups_form.expanded_person =
                                            if view.groups_form.expanded_person == Some(pid) {
                                                None
                                            } else {
                                                Some(pid)
                                            };
                                    }
                                    cx.notify();
                                },
                            )),
                        ),
                );

            // Compact inline role picker menu (only rendered when opened for this row)
            if manage && dropdown_open {
                row = row.child(
                    v_flex()
                        .id(("groups-role-choices", index))
                        .test_support()
                        .w_full()
                        .gap(t.space.hair)
                        .p(t.space.compact)
                        .sovra_surface(Surface::Matte, cx)
                        .children(ROLE_CHOICES.into_iter().map(|role: Role| {
                            let current_role = member.role;
                            h_flex()
                                .w_full()
                                .min_w_0()
                                .flex_wrap()
                                .items_center()
                                .justify_between()
                                .gap(t.space.small)
                                .child(
                                    design::button(
                                        ("groups-role-option", index * 10 + role as usize),
                                        role_name(role),
                                        cx,
                                    )
                                    .xsmall()
                                    .selected(role == current_role)
                                    .toggled(role == current_role)
                                    .accessibility_label(format!(
                                        "Set {}'s role to {}",
                                        member.name,
                                        role_name(role)
                                    ))
                                    .on_click(cx.listener(
                                        move |view, _, _, cx| {
                                            view.groups_form.role_dropdown_for = None;
                                            if role != current_role {
                                                sent_in(
                                                    shown,
                                                    GroupCommand::ChangeRole { person: pid, role },
                                                    cx,
                                                );
                                            }
                                            cx.notify();
                                        },
                                    )),
                                )
                                .child(
                                    caption(role_explained(role), cx)
                                        .flex_1()
                                        .min_w_0()
                                        .whitespace_normal(),
                                )
                        })),
                );
            }

            // Expanded device list + remove actions
            if expanded {
                let mut devs = v_flex().w_full().gap(t.space.hair).pl(t.space.medium);
                for (d_idx, (device_id, device)) in member.devices.iter().enumerate() {
                    let dev = *device_id;
                    let is_this = Some(dev) == me;
                    let online = is_this
                        || self.groups.last_seen.get(&dev).is_some_and(|at| {
                            now.millis().saturating_sub(at.millis()) < ONLINE_WINDOW_MS
                        });
                    devs = devs.child(
                        h_flex()
                            .id(("groups-computer", index * 100 + d_idx))
                            .test_support()
                            .w_full()
                            .flex_wrap()
                            .items_center()
                            .gap(t.space.small)
                            .child(status_dot(
                                if online {
                                    cx.theme().success
                                } else {
                                    t.text_secondary
                                },
                                cx,
                            ))
                            .child(
                                caption(
                                    if is_this {
                                        format!("{} (This computer)", device.name)
                                    } else {
                                        device.name.clone()
                                    },
                                    cx,
                                )
                                .flex_1()
                                .min_w_0(),
                            )
                            .when(manage && !is_this, |r| {
                                let device_name = device.name.clone();
                                r.child(
                                    design::button(
                                        ("groups-remove-device", index * 100 + d_idx),
                                        "Remove",
                                        cx,
                                    )
                                    .ghost()
                                    .xsmall()
                                    .accessibility_label(format!("Remove computer {device_name}"))
                                    .on_click(cx.listener(
                                        move |_, _, _, cx| {
                                            sent_in(
                                                shown,
                                                GroupCommand::RemoveComputer { device: dev },
                                                cx,
                                            );
                                        },
                                    )),
                                )
                            }),
                    );
                }
                if manage && !is_me {
                    if confirming_remove {
                        devs =
                            devs.child(
                                v_flex()
                                    .gap(t.space.hair)
                                    .p(t.space.compact)
                                    .sovra_surface(Surface::Matte, cx)
                                    .child(
                                        caption(removal_warning(&member.name), cx)
                                            .whitespace_normal(),
                                    )
                                    .child(
                                        h_flex()
                                            .gap(t.space.small)
                                            .child(
                                                design::button(
                                                    ("groups-remove-person-yes", index),
                                                    "Yes, remove",
                                                    cx,
                                                )
                                                .small()
                                                .danger()
                                                .on_click(cx.listener(move |view, _, _, cx| {
                                                    view.groups_form.confirm_remove = None;
                                                    sent_in(
                                                        shown,
                                                        GroupCommand::RemovePerson { person: pid },
                                                        cx,
                                                    );
                                                    cx.notify();
                                                })),
                                            )
                                            .child(
                                                design::button(
                                                    ("groups-remove-person-no", index),
                                                    "Cancel",
                                                    cx,
                                                )
                                                .ghost()
                                                .small()
                                                .on_click(cx.listener(|view, _, _, cx| {
                                                    view.groups_form.confirm_remove = None;
                                                    cx.notify();
                                                })),
                                            ),
                                    ),
                            );
                    } else {
                        let key = remove_key.clone();
                        devs = devs.child(
                            h_flex().child(
                                design::button(
                                    ("groups-remove-person", index),
                                    format!("Remove {} from group", member.name),
                                    cx,
                                )
                                .ghost()
                                .xsmall()
                                .on_click(cx.listener(
                                    move |view, _, _, cx| {
                                        view.groups_form.confirm_remove = Some(key.clone());
                                        cx.notify();
                                    },
                                )),
                            ),
                        );
                    }
                }
                row = row.child(devs);
            }
            members_box = members_box.child(row);
        }
        root = root.child(members_box);

        // Visual Circles manager
        root = root.child(self.render_circles_manager(cx));
        root.into_any_element()
    }

    fn render_circles_manager(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let Some(group) = self.groups.group.as_ref() else {
            return div().into_any_element();
        };
        let manage = self.groups.can_manage();
        let mut section = v_flex()
            .id("groups-departments")
            .test_support()
            .w_full()
            .gap(t.space.small)
            .pt(t.space.small)
            .border_t_1()
            .border_color(cx.theme().border)
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .child(heading("Circles", cx))
                    .when(manage, |row| {
                        row.child(
                            design::button("groups-circle-new", "+ New Circle", cx)
                                .small()
                                .on_click(cx.listener(|view, _, window, cx| {
                                    view.groups_form.circle_open = true;
                                    view.groups_form.editing_circle = None;
                                    view.groups_form.department_members.clear();
                                    view.groups_form.circle_problem = None;
                                    view.groups_form.department_name.update(cx, |input, cx| {
                                        input.set_value("", window, cx);
                                    });
                                    cx.notify();
                                })),
                        )
                    }),
            )
            .child(words(
                "Smaller private rooms inside this group (like Legal, Kitchen, or Parents). Only members you tick can see what's shared there.",
                cx,
            ));

        if group.departments.is_empty() && !self.groups_form.circle_open {
            section = section.child(caption("No circles yet.", cx));
        }

        for (index, (dept_id, dept)) in group.departments.iter().enumerate() {
            let id = *dept_id;
            let name = dept.name.clone();
            let members = dept.members.clone();
            let count = members.len();
            section = section.child(
                h_flex()
                    .id(("groups-department", index))
                    .test_support()
                    .w_full()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(t.space.small)
                    .p(t.space.compact)
                    .sovra_surface(Surface::Subtle, cx)
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(heading(name.clone(), cx))
                            .child(caption(
                                format!(
                                    "{count} {}",
                                    if count == 1 { "member" } else { "members" }
                                ),
                                cx,
                            )),
                    )
                    .when(manage, |row| {
                        row.child(
                            design::button(("groups-department-edit", index), "Edit members", cx)
                                .small()
                                .accessibility_label(format!("Edit members of circle {name}"))
                                .on_click(cx.listener(move |view, _, window, cx| {
                                    view.groups_form.circle_open = true;
                                    view.groups_form.editing_circle = Some(id);
                                    view.groups_form.department_members.clone_from(&members);
                                    view.groups_form.circle_problem = None;
                                    view.groups_form.department_name.update(cx, |input, cx| {
                                        input.set_value(name.clone(), window, cx);
                                    });
                                    cx.notify();
                                })),
                        )
                    }),
            );
        }

        if manage && self.groups_form.circle_open {
            let ticked = &self.groups_form.department_members;
            let editing_existing = self.groups_form.editing_circle.is_some();
            let mut editor = v_flex()
                .id("groups-circle-editor")
                .test_support()
                .w_full()
                .gap(t.space.small)
                .p(t.space.medium)
                .sovra_surface(Surface::Matte, cx)
                .border_1()
                .border_color(cx.theme().primary)
                .child(heading(
                    if editing_existing {
                        "Edit circle"
                    } else {
                        "New circle"
                    },
                    cx,
                ))
                .child(field(
                    "groups-department-name",
                    "Circle name",
                    &self.groups_form.department_name,
                    "Pick members below using checkboxes.",
                    cx,
                ))
                .child(
                    v_flex()
                        .gap(t.space.hair)
                        .children(group.people.iter().enumerate().map(|(idx, (pid, member))| {
                            let person = *pid;
                            let checked = ticked.contains(&person);
                            Checkbox::new(("groups-department-person", idx))
                                .cursor_pointer()
                                .label(member.name.clone())
                                .checked(checked)
                                .on_click(cx.listener(move |view, _, _, cx| {
                                    let set = &mut view.groups_form.department_members;
                                    if !set.remove(&person) {
                                        set.insert(person);
                                    }
                                    cx.notify();
                                }))
                        })),
                )
                .children(self.groups_form.circle_problem.map(|problem| {
                    caption(problem, cx)
                        .id("groups-department-problem")
                        .test_support()
                        .text_color(cx.theme().danger)
                }))
                .child(
                    h_flex()
                        .gap(t.space.small)
                        .child(
                            design::primary_button("groups-department-save", "Save Circle", cx)
                                .small()
                                .disabled(self.groups_form.circle_sent.is_some())
                                .on_click(cx.listener(|view, _, _, cx| {
                                    let name = value(&view.groups_form.department_name, cx);
                                    let existing_slug = view
                                        .groups_form
                                        .editing_circle
                                        .and_then(|id| {
                                            view.groups
                                                .group
                                                .as_ref()?
                                                .departments
                                                .get(&id)
                                                .map(|d| d.slug.clone())
                                        })
                                        .or_else(|| {
                                            view.groups
                                                .group
                                                .as_ref()?
                                                .departments
                                                .values()
                                                .find(|d| d.name.eq_ignore_ascii_case(&name))
                                                .map(|d| d.slug.clone())
                                        });
                                    let slug = if let Some(found) = existing_slug {
                                        found
                                    } else {
                                        let mut slug_source = String::new();
                                        let mut prev_dash = true;
                                        for ch in name.to_lowercase().chars() {
                                            if ch.is_ascii_alphanumeric() {
                                                slug_source.push(ch);
                                                prev_dash = false;
                                            } else if !prev_dash {
                                                slug_source.push('-');
                                                prev_dash = true;
                                            }
                                        }
                                        let slug_source = slug_source.trim_matches('-').to_owned();
                                        let Ok(slug) = DepartmentId::new(&slug_source) else {
                                            view.groups_form.circle_problem =
                                                Some("Type a circle name with letters or numbers.");
                                            cx.notify();
                                            return;
                                        };
                                        slug
                                    };
                                    view.groups_form.circle_problem = None;
                                    let members = view.groups_form.department_members.clone();
                                    let command = GroupCommand::SetDepartment {
                                        slug: slug.clone(),
                                        name: name.clone(),
                                        members: members.clone(),
                                    };
                                    view.groups_form.circle_sent = view
                                        .sent_to_shown(command, cx)
                                        .then_some((slug, name, members));
                                    cx.notify();
                                })),
                        )
                        .child(
                            design::button("groups-circle-cancel", "Cancel", cx)
                                .ghost()
                                .small()
                                .on_click(cx.listener(|view, _, _, cx| {
                                    view.groups_form.circle_open = false;
                                    view.groups_form.editing_circle = None;
                                    view.groups_form.circle_problem = None;
                                    cx.notify();
                                })),
                        ),
                );
            if !editing_existing && self.groups_form.editing_circle.is_none() {
                editor = editor.child(caption(
                    "Members ticked here will receive past messages from this circle right away.",
                    cx,
                ));
            }
            section = section.child(editor);
        }

        section.into_any_element()
    }
}

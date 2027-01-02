//! What stands beside a project's name: one button that adds anything to it,
//! sharing, and a menu with what is done once in a while.
use super::*;
use gpui_kit::FontWeight;
use gpui_kit::component::button::Button;
use gpui_kit::component::popover::Popover;
use sovra_core::projects::LiveItem;

/// A menu open under its button. Only one of them is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Menu {
    Add,
    More,
}

/// One press in a menu.
pub(super) fn item(
    id: &'static str,
    icon: IconName,
    words: impl Into<SharedString>,
    cx: &Context<ProjectsView>,
) -> Button {
    let t = design::tokens(cx);
    design::menu_row(id, Some(icon), words, cx)
        .px(t.space.small)
        .min_h(t.layout.compact_control_height)
        .font_weight(FontWeight::NORMAL)
}

impl ProjectsView {
    /// The buttons at the end of the bar. The shell is drawing itself when it
    /// asks for them, so it hands over itself and is not to be read here.
    pub(crate) fn bar(
        &self,
        shell: &Shell,
        project: &Project,
        compact: bool,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let adding = shell.state.projects.adding.as_ref() == Some(&project.id);
        let add = design::calm_button("project-add", if adding { "Adding…" } else { "Add" }, cx)
            .icon(IconName::Plus)
            .track_focus(&self.add_focus)
            // A screen reader says whether what it opens is showing.
            .toggled(self.menu == Some(Menu::Add))
            .tooltip("Add files, a note, a task, a meeting or a chat");
        let mut bar = vec![if adding {
            design::resting(add, true, cx).into_any_element()
        } else {
            self.opens(Menu::Add, add, cx)
        }];
        if !compact {
            let shared = is_shared(shell, project, cx);
            bar.push(
                self.share_button(shared, false, cx)
                    .text_color(design::tokens(cx).text_secondary)
                    .into_any_element(),
            );
        }
        let more = design::quiet_icon_button(
            "project-more",
            IconName::Ellipsis,
            "More for this project",
            cx,
        )
        .track_focus(&self.more_focus)
        .toggled(self.menu == Some(Menu::More));
        bar.push(self.opens(Menu::More, more, cx));
        bar
    }

    fn share_button(&self, shared: bool, in_menu: bool, cx: &Context<Self>) -> Button {
        let open = self.panel == Panel::Share;
        let words = if shared { "Shared" } else { "Share" };
        let button = if in_menu {
            item("project-share", IconName::Users, words, cx)
        } else {
            design::button("project-share", words, cx)
                .ghost()
                .icon(IconName::Users)
        };
        button
            .tooltip("Share this project with your group")
            .toggled(open)
            .on_click(cx.listener(|view, _, _, cx| {
                if view.panel == Panel::Share {
                    view.step_back(cx);
                    return;
                }
                view.picked(cx);
                view.reset_share(cx);
                view.shared_from = match view.panel {
                    // What was open there is put away by leaving it.
                    Panel::Reader | Panel::Name | Panel::About | Panel::Note => Panel::Closed,
                    panel => panel,
                };
                view.go(Panel::Share, cx);
            }))
    }

    /// `button` with its menu under it.
    fn opens(&self, menu: Menu, button: Button, cx: &Context<Self>) -> AnyElement {
        let view = cx.entity().downgrade();
        Popover::new(match menu {
            Menu::Add => "project-add-menu",
            Menu::More => "project-more-menu",
        })
        .anchor(gpui_kit::Anchor::TopRight)
        .open(self.menu == Some(menu))
        .on_open_change(cx.listener(move |view, open: &bool, _, cx| {
            if *open {
                view.menu_scroll.set_offset(gpui_kit::Point::default());
                view.menu = Some(menu);
            } else if view.menu == Some(menu) {
                view.menu = None;
                view.menu_closed = Some(view.focus_of(menu));
            }
            cx.notify();
        }))
        .trigger(button)
        .content(move |_, _, cx| {
            let sheet = view
                .update(cx, |view, cx| match menu {
                    Menu::Add => view.add_menu(cx),
                    Menu::More => view.more_menu(cx),
                })
                .unwrap_or_else(|_| div().into_any_element());
            parts::floating("project-menu-popup", sheet)
        })
        .into_any_element()
    }

    pub(super) fn focus_of(&self, menu: Menu) -> gpui_kit::FocusHandle {
        match menu {
            Menu::Add => self.add_focus.clone(),
            Menu::More => self.more_focus.clone(),
        }
    }

    /// The menu has done its work, and what it leads to is in the list.
    fn picked(&mut self, cx: &mut Context<Self>) {
        self.menu = None;
        let _ = self.shell.update(cx, Shell::reveal_project_tools);
        cx.notify();
    }

    /// What a menu's lines stand in. A long one scrolls.
    pub(super) fn sheet(
        &self,
        id: &'static str,
        name: SharedString,
        cx: &App,
    ) -> impl IntoElement + gpui_kit::ParentElement + gpui_kit::StatefulInteractiveElement + use<>
    {
        let t = design::tokens(cx);
        let rows = self
            .shell
            .upgrade()
            .map_or(0., |shell| shell.read(cx).window_rems.1);
        // It opens under the top bar and the project's own.
        let bars = gpui_kit::Rems(t.layout.popover_reserve.0 + t.layout.control_height.0);
        v_flex()
            .id(id)
            .test_support()
            .role(Role::Group)
            .aria_label(name)
            .w(t.layout.composer_menu_width)
            .max_h(design::fit_within(
                rows,
                bars,
                t.layout.notification_panel_max_height,
            ))
            .min_h_0()
            .overflow_y_scroll()
            .gap(t.space.hair)
    }

    fn add_menu(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        self.sheet("project-add-panel", "Add to this project".into(), cx)
            .child(design::in_sight(
                item(
                    "project-add-files",
                    IconName::FileText,
                    "Files from this computer",
                    cx,
                )
                .on_click(cx.listener(|view, _, window, cx| {
                    view.menu = None;
                    view.choose(false, window, cx);
                })),
            ))
            .child(design::in_sight(
                item("project-add-folder", IconName::Folder, "A folder", cx).on_click(cx.listener(
                    |view, _, window, cx| {
                        view.menu = None;
                        view.choose(true, window, cx);
                    },
                )),
            ))
            .child(design::in_sight(
                item("project-add-note", IconName::StickyNote, "A note", cx).on_click(cx.listener(
                    |view, _, window, cx| {
                        view.picked(cx);
                        view.write_note(window, cx);
                    },
                )),
            ))
            .child(design::in_sight(
                item("project-add-task", IconName::ListTodo, "A task", cx).on_click(cx.listener(
                    |view, _, window, cx| {
                        view.picked(cx);
                        view.new_task(window, cx);
                    },
                )),
            ))
            .child(design::in_sight(
                item("project-add-board", IconName::SquareKanban, "A board", cx).on_click(
                    cx.listener(|view, _, window, cx| {
                        view.picked(cx);
                        view.new_board(window, cx);
                    }),
                ),
            ))
            .child(design::in_sight(
                item("project-add-meeting", IconName::Calendar, "A meeting", cx).on_click(
                    cx.listener(|view, _, window, cx| {
                        view.picked(cx);
                        view.new_meeting(window, cx);
                    }),
                ),
            ))
            .child(design::in_sight(
                item("project-record", IconName::Video, "A recording", cx).on_click(cx.listener(
                    |view, _, _, cx| {
                        view.picked(cx);
                        view.go(Panel::Record, cx);
                    },
                )),
            ))
            .child(design::in_sight(
                item(
                    "project-add-new-chat",
                    IconName::MessageCirclePlus,
                    "A new chat",
                    cx,
                )
                .on_click(cx.listener(|view, _, window, cx| {
                    view.menu = None;
                    view.start_chat(window, cx);
                })),
            ))
            .child(design::in_sight(
                item(
                    "project-add-chat",
                    IconName::MessageCircle,
                    "A chat you already had",
                    cx,
                )
                .on_click(cx.listener(|view, _, _, cx| {
                    view.picked(cx);
                    view.go(Panel::Chats, cx);
                })),
            ))
            .child(design::in_sight(
                item("project-add-code", IconName::Code, "A coding project", cx).on_click(
                    cx.listener(|view, _, _, cx| {
                        view.picked(cx);
                        view.list_code(cx);
                    }),
                ),
            ))
            .child(div().px(t.space.small).pt(t.space.compact).child(caption(
                "project-add-help",
                "You can also drag files here. Files are copied. A folder stays where it is and Sovra keeps up with it.",
                cx,
            )))
            .map(|menu| design::follows_keyboard(&self.menu_scroll, menu))
            .into_any_element()
    }

    fn more_menu(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(shell) = self.shell.upgrade() else {
            return div().into_any_element();
        };
        let (project, place, shared, can_share) = {
            let shell = shell.read(cx);
            let Some(project) = shell.state.projects.opened().cloned() else {
                return div().into_any_element();
            };
            let shared = is_shared(shell, &project, cx);
            let can_share = shell
                .groups(cx)
                .project_groups
                .iter()
                .any(|group| group.audience.can_share);
            (project, shell.project_place(), shared, can_share)
        };
        let t = design::tokens(cx);
        let armed = PendingDelete::is(cx, &PendingDelete::project(&project.id));
        let (name, about, delete_id) = (
            project.name.clone(),
            project.about.clone(),
            project.id.clone(),
        );
        let roomy = self.wants_room();
        self.sheet("project-more-actions", "More for this project".into(), cx)
            .when(place.compact, |menu| {
                menu.child(design::in_sight(self.share_button(shared, true, cx)))
            })
            .child(design::in_sight(
                item("project-rename", IconName::Pencil, "Rename", cx).on_click(cx.listener(
                    move |view, _, window, cx| {
                        view.picked(cx);
                        view.rename_project(name.clone(), window, cx);
                    },
                )),
            ))
            .child(design::in_sight(
                item("project-about", IconName::Info, "Instructions", cx)
                    .tooltip("What every chat in this project should know")
                    .on_click(cx.listener(move |view, _, window, cx| {
                        view.picked(cx);
                        view.write_about(about.clone(), window, cx);
                    })),
            ))
            .child(design::in_sight(
                item("project-agents", IconName::Bot, "Helpers", cx)
                    .tooltip("Choose who answers in this chat")
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.picked(cx);
                        view.go(Panel::Agents, cx);
                    })),
            ))
            .when(can_share, |menu| {
                let project = project.clone();
                menu.child(design::in_sight(
                    item(
                        "project-share-live",
                        IconName::Share2,
                        "Share a live copy…",
                        cx,
                    )
                    .tooltip("A copy the group can work on together")
                    .on_click(cx.listener(move |view, _, window, cx| {
                        view.menu = None;
                        let item = crate::group_share_sheet::ShareItem::Project {
                            project_id: project.id.clone(),
                            name: project.name.clone(),
                            about: project.about.clone(),
                            live: true,
                            from: project.words_from(&LiveItem::About),
                        };
                        let _ = view.shell.update(cx, |shell, cx| {
                            shell.open_share_sheet(item, window, cx);
                        });
                        cx.notify();
                    })),
                ))
            })
            .when(place.split, |menu| {
                let words = if place.wide(roomy) {
                    "Make this side narrower"
                } else {
                    "Make this side wider"
                };
                menu.child(design::in_sight(
                    item("project-width", IconName::MoveHorizontal, words, cx).on_click(
                        cx.listener(move |view, _, _, cx| {
                            view.menu = None;
                            let _ = view
                                .shell
                                .update(cx, |shell, cx| shell.widen_project_tools(roomy, cx));
                            cx.notify();
                        }),
                    ),
                ))
            })
            .when(place.dock, |menu| {
                let (icon, words) = if place.full {
                    (IconName::Minimize, "Show the chat beside this")
                } else {
                    (IconName::Maximize, "Fill the page")
                };
                menu.child(design::in_sight(
                    item("project-expand", icon, words, cx).on_click(cx.listener(
                        |view, _, _, cx| {
                            view.menu = None;
                            let _ = view.shell.update(cx, Shell::fill_project_page);
                            cx.notify();
                        },
                    )),
                ))
            })
            .child(design::in_sight(
                item(
                    "project-delete",
                    IconName::Trash,
                    if armed {
                        "Delete project?"
                    } else {
                        "Delete project"
                    },
                    cx,
                )
                .tooltip(if armed {
                    "Click again to delete. You can restore it under Recently deleted."
                } else {
                    "Put this project and its chats away. Your own folders are not touched."
                })
                .when(armed, |button| {
                    button
                        .text_color(t.board.failed)
                        .bg(t.board.failed_soft)
                        .font_weight(FontWeight::MEDIUM)
                })
                // The menu stays, so that the second press is in the same place.
                .on_click(cx.listener(move |view, _, window, cx| {
                    let id = delete_id.clone();
                    let _ = view.shell.update(cx, |shell, cx| {
                        shell.request_delete_project(&id, window, cx);
                    });
                    cx.notify();
                })),
            ))
            .map(|menu| design::follows_keyboard(&self.menu_scroll, menu))
            .into_any_element()
    }

    /// Starts an empty chat in the open project and leaves the list for it.
    pub(super) fn start_chat(&self, window: &mut Window, cx: &mut Context<Self>) {
        let shell = self.shell.clone();
        // The shell looks at this page on the way.
        window.defer(cx, move |window, cx| {
            let _ = shell.update(cx, |shell, cx| shell.new_project_chat(window, cx));
        });
        cx.notify();
    }
}

fn is_shared(shell: &Shell, project: &Project, cx: &App) -> bool {
    let groups = &shell.groups(cx).project_groups;
    groups.iter().any(|group| {
        sharing::Target::of(group, groups, Some(&project.id))
            .mine
            .is_some()
    })
}

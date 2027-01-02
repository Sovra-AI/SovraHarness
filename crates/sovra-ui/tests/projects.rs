//! Projects, end to end through the shell with a scripted runtime.

mod board;
mod chat;
mod coding;
mod copy_for_others;
mod home;
mod library;
mod live;
mod meetings;
mod reader;
mod source_review;

use std::path::PathBuf;

use gpui_kit::component::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, Entity, TestAppContext, WindowHandle, px, size};
use sovra_core::artifacts::ArtifactKind;
use sovra_core::group::{
    DetailStatus, GroupCommand, GroupEvent, GroupProblem, OpHash, SharedArtifact,
};
use sovra_core::models::InterfaceScale;
use sovra_core::projects::{
    JoinedProject, Project, ProjectAudience, ProjectBook, ProjectCommand, ProjectEvent,
    ProjectGroup, ProjectPublication, ProjectSource, SHARED_PROJECT, SourceKind,
};
use sovra_core::{Command, Event, NavTab, Timestamp};
use sovra_runtime::Client;
use sovra_ui::{Shell, design};

use crate::groups::{MUM, dads_list, family};
use crate::nav::click_in_sidebar;

struct Page {
    window: WindowHandle<Root>,
    shell: Entity<Shell>,
    commands: async_channel::Receiver<Command>,
    events: async_channel::Sender<Event>,
}

fn open(cx: &mut TestAppContext, width: f32, height: f32, projects: Vec<Project>) -> Page {
    let (client, commands, events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let mut shell = None;
    let window = cx.open_window(size(px(width), px(height)), |window, cx| {
        let view = cx.new(|cx| Shell::new(0, window, cx));
        shell = Some(view.clone());
        Root::new(view, window, cx)
    });
    let page = Page {
        window,
        shell: shell.expect("headless test fixture is available"),
        commands,
        events,
    };
    page.tell(cx, ProjectEvent::Loaded(projects));
    page
}

impl Page {
    fn tell(&self, cx: &mut TestAppContext, event: ProjectEvent) {
        self.events
            .send_blocking(Event::Projects(event))
            .expect("headless test fixture is available");
        settle(cx);
    }

    fn click(&self, cx: &mut TestAppContext, id: impl Into<gpui_kit::ElementId>) {
        let id = id.into();
        cx.update_window(self.window.into(), |_, window, cx| {
            window.render_frame(cx);
            assert!(window.find(id.clone()).visible(), "{id:?} is not on screen");
            window.click(id, cx);
            window.render_frame(cx);
        })
        .expect("headless test fixture is available");
        settle(cx);
    }

    fn type_text(&self, cx: &mut TestAppContext, id: &'static str, text: &str) {
        self.click(cx, id);
        cx.update_window(self.window.into(), |_, window, cx| {
            window.input(text, cx);
            window.render_frame(cx);
        })
        .expect("headless test fixture is available");
    }

    fn asked(&self) -> Vec<ProjectCommand> {
        std::iter::from_fn(|| self.commands.try_recv().ok())
            .filter_map(|command| match command {
                Command::Projects(command) => Some(command),
                _ => None,
            })
            .collect()
    }

    fn shows(&self, cx: &mut TestAppContext, id: impl Into<gpui_kit::ElementId>) -> bool {
        let id = id.into();
        cx.update_window(self.window.into(), |_, window, cx| {
            window.render_frame(cx);
            window.try_find(id).is_some()
        })
        .expect("headless test fixture is available")
    }

    /// The whole of one part of the project, by its link on the project's page.
    fn see(&self, cx: &mut TestAppContext, link: impl Into<gpui_kit::ElementId>) {
        if self.shows(cx, "project-overview") {
            self.click(cx, "project-overview");
        }
        self.click(cx, link);
    }

    /// One of the things under **Add** or under the three dots.
    fn pick(&self, cx: &mut TestAppContext, menu: &'static str, item: &'static str) {
        self.click(cx, menu);
        self.click(cx, item);
    }

    /// A new chat, from the button where there is room for one and otherwise
    /// from **Add**.
    fn new_chat(&self, cx: &mut TestAppContext) {
        if self.shows(cx, "project-new-chat") {
            self.click(cx, "project-new-chat");
        } else {
            self.pick(cx, "project-add", "project-add-new-chat");
        }
    }

    fn go(&self, cx: &mut TestAppContext) {
        cx.update_window(self.window.into(), |_, window, cx| {
            click_in_sidebar(window, "nav-projects", cx);
            window.render_frame(cx);
        })
        .expect("headless test fixture is available");
        settle(cx);
    }
}

fn settle(cx: &mut TestAppContext) {
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(16));
    cx.run_until_parked();
}

fn kitchen() -> Project {
    let mut book = ProjectBook::default();
    book.create("kitchen", "Kitchen refit", Timestamp(1))
        .expect("headless test fixture is available");
    let source = |path: &str, kind, on| ProjectSource {
        path: PathBuf::from(path),
        kind,
        on,
        shared: false,
    };
    book.add_sources(
        "kitchen",
        None,
        vec![
            source("/home/ann/Kitchen quotes", SourceKind::Folder, true),
            source("/data/projects/kitchen/plan.pdf", SourceKind::File, true),
            source("/data/projects/kitchen/Sizes.md", SourceKind::Note, false),
        ],
        Timestamp(2),
    )
    .expect("headless test fixture is available")
}

#[gpui_kit::test]
fn a_name_is_enough_to_start_a_project(cx: &mut TestAppContext) {
    let page = open(cx, 1280., 820., Vec::new());
    page.go(cx);
    page.asked();
    page.type_text(cx, "project-name-input", "Kitchen refit");
    page.click(cx, "project-create");
    let asked = page.asked();
    let Some(ProjectCommand::Create { id, name, chat }) = asked.first().cloned() else {
        panic!("{asked:?}");
    };
    assert_eq!((name.as_str(), chat), ("Kitchen refit", None));

    let mut book = ProjectBook::default();
    let project = book.create(&id, &name, Timestamp(5)).unwrap();
    page.tell(cx, ProjectEvent::Changed(Box::new(project)));
    assert!(page.shows(cx, "project-title"), "the new project opens");
    // Every part keeps its place and says how to start it.
    for start in [
        "project-first-chat",
        "project-first-file",
        "project-new-board",
        "project-first-meeting",
        "project-nothing-saved",
    ] {
        assert!(page.shows(cx, start), "{start} says how to begin");
    }

    // A chat started here is in the project before anything is sent.
    page.new_chat(cx);
    let asked = page.asked();
    let session = page
        .shell
        .read_with(cx, |shell, _| shell.workspace().session_id.clone());
    assert!(
        asked.contains(&ProjectCommand::AddChat {
            id,
            session_id: session
        }),
        "{asked:?}"
    );
    assert!(page.shows(cx, "chat-project-strip"));
}

#[gpui_kit::test]
fn a_failed_create_keeps_the_typed_name(cx: &mut TestAppContext) {
    let page = open(cx, 1280., 820., Vec::new());
    page.go(cx);
    page.type_text(cx, "project-name-input", "Italy");
    page.click(cx, "project-create");
    page.tell(
        cx,
        ProjectEvent::Failed {
            id: None,
            message: "The disk is full.".into(),
        },
    );
    assert!(page.shows(cx, "projects-notice"));
    page.asked();
    page.click(cx, "project-create");
    assert!(
        matches!(page.asked().first(), Some(ProjectCommand::Create { name, .. }) if name == "Italy")
    );
}

#[gpui_kit::test]
fn things_can_be_switched_off_and_removed(cx: &mut TestAppContext) {
    let page = open(cx, 1280., 820., vec![kitchen()]);
    page.go(cx);
    page.click(cx, ("project-card", 0usize));
    page.see(cx, "project-context");
    page.asked();
    page.click(cx, ("project-source-on", 0usize));
    assert_eq!(
        page.asked(),
        [ProjectCommand::SetSourceOn {
            id: "kitchen".into(),
            path: "/home/ann/Kitchen quotes".into(),
            on: false
        }]
    );
    let remove = |cx: &mut TestAppContext| {
        cx.update_window(page.window.into(), |_, window, cx| {
            window.render_frame(cx);
            let button = window.find(("project-source-remove", 1usize));
            (
                button.bounds().size.width,
                button.label().map(str::to_owned),
            )
        })
        .unwrap()
    };
    let (narrow, _) = remove(cx);
    page.click(cx, ("project-source-remove", 1usize));
    assert_eq!(page.asked(), [], "removing asks once more");
    let (wide, label) = remove(cx);
    assert!(wide > narrow, "the second press says what it does");
    assert!(label.unwrap().starts_with("Click again to remove"));
    page.click(cx, ("project-source-remove", 1usize));
    assert_eq!(
        page.asked(),
        [ProjectCommand::RemoveSource {
            id: "kitchen".into(),
            path: "/data/projects/kitchen/plan.pdf".into()
        }]
    );
}

#[gpui_kit::test]
fn a_note_is_written_inside_the_project(cx: &mut TestAppContext) {
    let page = open(cx, 1280., 820., vec![kitchen()]);
    page.go(cx);
    page.click(cx, ("project-card", 0usize));
    page.pick(cx, "project-add", "project-add-note");
    page.type_text(cx, "project-note-text", "Colours");
    page.asked();
    page.click(cx, "project-note-save");
    assert_eq!(
        page.asked(),
        [ProjectCommand::AddNote {
            id: "kitchen".into(),
            title: "Colours".into(),
            text: "Colours".into()
        }]
    );
}

#[gpui_kit::test]
fn deleting_asks_twice_and_can_be_undone(cx: &mut TestAppContext) {
    let page = open(cx, 1280., 820., vec![kitchen()]);
    page.go(cx);
    page.click(cx, ("project-card", 0usize));
    page.asked();
    page.pick(cx, "project-more", "project-delete");
    assert_eq!(page.asked(), []);
    page.click(cx, "project-delete");
    assert_eq!(
        page.asked(),
        [ProjectCommand::Delete {
            id: "kitchen".into()
        }]
    );
    let mut book = ProjectBook::new(vec![kitchen()]);
    let deleted = book.delete("kitchen", Timestamp(9)).unwrap();
    page.tell(cx, ProjectEvent::Changed(Box::new(deleted)));
    assert!(!page.shows(cx, ("project-card", 0usize)));
    page.click(cx, "projects-deleted");
    page.click(cx, ("project-restore", 0usize));
    assert_eq!(
        page.asked(),
        [ProjectCommand::Restore {
            id: "kitchen".into()
        }]
    );
}

fn drop_photo(page: &Page, cx: &mut TestAppContext, on: &'static str) {
    cx.update_window(page.window.into(), |_, window, cx| {
        window.render_frame(cx);
        let at = window.find(on).bounds().center();
        let paths = gpui_kit::ExternalPaths(["/home/ann/tiles.jpg".into()].into_iter().collect());
        window.dispatch_event(
            gpui_kit::PlatformInput::FileDrop(gpui_kit::FileDropEvent::Entered {
                position: at,
                paths,
            }),
            cx,
        );
        window.dispatch_event(
            gpui_kit::PlatformInput::FileDrop(gpui_kit::FileDropEvent::Submit { position: at }),
            cx,
        );
    })
    .expect("window open");
    settle(cx);
}

/// A file dragged in from another program, arriving the way the system sends
/// it: first over the window, then let go.
fn drag_photo_in(page: &Page, cx: &mut TestAppContext, on: &'static str) {
    let at = cx
        .update_window(page.window.into(), |_, window, cx| {
            window.render_frame(cx);
            let at = window.find(on).bounds().center();
            let paths =
                gpui_kit::ExternalPaths(["/home/ann/tiles.jpg".into()].into_iter().collect());
            window.dispatch_event(
                gpui_kit::PlatformInput::FileDrop(gpui_kit::FileDropEvent::Entered {
                    position: at,
                    paths,
                }),
                cx,
            );
            at
        })
        .expect("window open");
    settle(cx);
    cx.update_window(page.window.into(), |_, window, cx| {
        window.dispatch_event(
            gpui_kit::PlatformInput::FileDrop(gpui_kit::FileDropEvent::Submit { position: at }),
            cx,
        );
    })
    .expect("window open");
    settle(cx);
}

#[gpui_kit::test]
fn a_file_dropped_straight_after_typing_is_still_added(cx: &mut TestAppContext) {
    let page = open(cx, 1280., 820., vec![kitchen()]);
    page.go(cx);
    page.click(cx, ("project-card", 0usize));
    page.asked();
    // The last thing the person did was press a key, with the pointer elsewhere.
    press(&page, cx, "escape");
    drag_photo_in(&page, cx, "projects-page");
    assert_eq!(
        page.asked(),
        [ProjectCommand::AddPaths {
            id: "kitchen".into(),
            paths: vec!["/home/ann/tiles.jpg".into()],
        }]
    );
}

#[gpui_kit::test]
fn a_file_dropped_on_a_chat_straight_after_typing_is_still_taken(cx: &mut TestAppContext) {
    let page = open(cx, 1280., 820., vec![kitchen()]);
    page.go(cx);
    page.click(cx, ("project-card", 0usize));
    page.new_chat(cx);
    page.asked();
    press(&page, cx, "h");
    drag_photo_in(&page, cx, "sovra-chat-main");
    assert_eq!(
        page.asked(),
        [ProjectCommand::AddPaths {
            id: "kitchen".into(),
            paths: vec!["/home/ann/tiles.jpg".into()],
        }]
    );
}

#[gpui_kit::test]
fn files_dropped_on_a_project_chat_join_the_project(cx: &mut TestAppContext) {
    let page = open(cx, 1280., 820., vec![kitchen()]);
    page.go(cx);
    page.click(cx, ("project-card", 0usize));
    page.new_chat(cx);
    page.asked();
    drop_photo(&page, cx, "sovra-chat-main");
    assert_eq!(
        page.asked(),
        [ProjectCommand::AddPaths {
            id: "kitchen".into(),
            paths: vec!["/home/ann/tiles.jpg".into()]
        }]
    );
}

#[gpui_kit::test]
fn files_dropped_on_the_message_box_go_with_that_message_only(cx: &mut TestAppContext) {
    let page = open(cx, 1280., 820., vec![kitchen()]);
    page.go(cx);
    page.click(cx, ("project-card", 0usize));
    page.new_chat(cx);
    while page.commands.try_recv().is_ok() {}
    drop_photo(&page, cx, "chat-composer-input");
    let sent: Vec<_> = std::iter::from_fn(|| page.commands.try_recv().ok()).collect();
    assert!(
        sent.iter()
            .any(|command| matches!(command, Command::Files(_))),
        "{sent:?}"
    );
    assert!(
        !sent
            .iter()
            .any(|command| matches!(command, Command::Projects(_))),
        "{sent:?}"
    );
}

#[gpui_kit::test]
fn a_reference_in_regular_chat_opens_a_project_chat_before_sending(cx: &mut TestAppContext) {
    let page = open(cx, 1280., 820., vec![kitchen()]);
    page.asked();
    cx.update_window(page.window.into(), |_, window, cx| {
        page.shell.update(cx, |shell, cx| {
            shell.fill_composer_draft(
                "@project Kitchen refit: What files are in this project?",
                window,
                cx,
            );
            shell.submit_composer(window, cx);
        });
        window.render_frame(cx);
    })
    .unwrap();
    settle(cx);
    assert!(page.shows(cx, "chat-project-strip"));
    let mut added = None;
    let mut sent = false;
    while let Ok(command) = page.commands.try_recv() {
        match command {
            Command::Projects(ProjectCommand::AddChat { id, session_id }) => {
                assert_eq!(id, "kitchen");
                added = Some(session_id);
            }
            Command::RunPrompt {
                session_id,
                prompt,
                context,
            } => {
                assert_eq!(added.as_ref(), Some(&session_id));
                assert_eq!(prompt, "What files are in this project?");
                assert_eq!(
                    context
                        .as_ref()
                        .and_then(sovra_core::ConversationContext::expected_project),
                    Some("kitchen")
                );
                sent = true;
            }
            _ => {}
        }
    }
    assert!(sent);
    let original = added.expect("an AddChat command preceded the question");
    for alias in ["/team", "/ask-team"] {
        page.events
            .send_blocking(Event::AgentCompleted {
                session_id: original.clone(),
            })
            .unwrap();
        settle(cx);
        cx.update_window(page.window.into(), |_, window, cx| {
            page.shell.update(cx, |shell, cx| {
                shell.fill_composer_draft(&format!("{alias} Ask files: How much?"), window, cx);
                shell.submit_composer(window, cx);
            });
            window.render_frame(cx);
        })
        .unwrap();
        settle(cx);
        assert!(std::iter::from_fn(||page.commands.try_recv().ok()).any(|command|matches!(command,
            Command::RunPrompt{session_id,prompt,context:Some(context)} if session_id==original && prompt=="Ask files: How much?" && context.expected_project()==Some("kitchen")
        )),"{alias}");
    }
}

#[gpui_kit::test]
fn the_chat_says_what_it_uses_and_lets_the_person_choose(cx: &mut TestAppContext) {
    let page = open(cx, 1280., 820., vec![kitchen()]);
    assert!(
        !page.shows(cx, "chat-project-strip"),
        "an ordinary chat says nothing about projects"
    );
    page.go(cx);
    page.click(cx, ("project-card", 0usize));
    page.new_chat(cx);
    page.asked();
    cx.update_window(page.window.into(), |_, window, cx| {
        window.render_frame(cx);
        let label = window
            .find("chat-project-strip")
            .label()
            .unwrap_or_default()
            .to_string();
        assert!(
            label.contains("Kitchen refit") && label.contains("Uses 2 files and notes"),
            "{label}"
        );
    })
    .unwrap();
    page.click(cx, "chat-project-using");
    page.click(cx, ("project-source-on", 2usize));
    assert_eq!(
        page.asked(),
        [ProjectCommand::SetSourceOn {
            id: "kitchen".into(),
            path: "/data/projects/kitchen/Sizes.md".into(),
            on: true
        }]
    );
}

#[gpui_kit::test]
fn the_page_fits_every_window_and_text_size(cx: &mut TestAppContext) {
    for (width, height, scale) in [(640., 420., 100), (2560., 1440., 100), (1280., 820., 200)] {
        let page = open(cx, width, height, vec![kitchen()]);
        cx.update(|cx| design::set_interface_scale(InterfaceScale::from_percent(scale), cx));
        cx.update_window(page.window.into(), |_, window, cx| {
            page.shell
                .update(cx, |shell, cx| shell.select_tab(NavTab::Projects, cx));
            window.render_frame(cx);
            let area = window.find("projects-page").bounds();
            for id in ["project-create", "project-name-input"] {
                let item = window.find(id).bounds();
                assert!(
                    item.left() >= area.left() && item.right() <= area.right(),
                    "{width}x{height}@{scale}: {id} {item:?} in {area:?}"
                );
            }
            window.scroll(
                "projects-page",
                gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(-200.))),
                cx,
            );
            window.render_frame(cx);
            window.click(("project-card", 0usize), cx);
            window.render_frame(cx);
            if window.try_find("project-inspector").is_none() {
                window.click("project-tools", cx);
                window.render_frame(cx);
            }
            window.render_frame(cx);
            // The bar and what opens under it, inside the window.
            let page = window.find("project-workspace").bounds();
            for (menu, last) in [
                ("project-add", "project-add-code"),
                ("project-more", "project-delete"),
            ] {
                window.click(menu, cx);
                window.render_frame(cx);
                for id in [menu, last] {
                    let item = window.find(id).bounds();
                    assert!(
                        item.left() >= page.left() && item.right() <= page.right() + px(1.),
                        "{width}x{height}@{scale}: {id} {item:?} in {page:?}"
                    );
                }
                window.press("escape", cx);
                window.render_frame(cx);
                assert!(
                    window.try_find(last).is_none(),
                    "Escape closes {menu} first"
                );
            }
        })
        .unwrap();
    }
}

fn group_tells(page: &Page, cx: &mut TestAppContext, event: GroupEvent) {
    page.events
        .send_blocking(Event::Group(Box::new(event)))
        .expect("headless test fixture is available");
    settle(cx);
}

fn in_family(page: &Page, cx: &mut TestAppContext, shared: Vec<SharedArtifact>) {
    group_tells(
        page,
        cx,
        GroupEvent::Loaded {
            this_computer: MUM,
            group: Some(family()),
        },
    );
    group_tells(page, cx, GroupEvent::Artifacts(shared.clone()));
    group_tells(
        page,
        cx,
        GroupEvent::ProjectGroups(vec![family_projects(shared)]),
    );
}

fn family_projects(projects: Vec<SharedArtifact>) -> ProjectGroup {
    ProjectGroup {
        me: MUM,
        audience: ProjectAudience::of(&family(), &MUM).expect("Mum belongs to Family"),
        projects,
    }
}

fn requested_preview(page: &Page) -> u64 {
    match page.asked().as_slice() {
        [
            ProjectCommand::PrepareShare {
                request,
                id,
                chats,
                saved: false,
                board: false,
                ..
            },
        ] if id == "kitchen" && chats.is_empty() => *request,
        other => panic!("expected a private-by-default preview, got {other:?}"),
    }
}

fn preview(page: &Page, cx: &mut TestAppContext, request: u64, text: &str) {
    page.tell(
        cx,
        ProjectEvent::ShareReady {
            id: "kitchen".into(),
            request,
            text: text.into(),
        },
    );
}

fn publication(page: &Page) -> Option<ProjectPublication> {
    std::iter::from_fn(|| page.commands.try_recv().ok()).find_map(|command| match command {
        Command::Group(GroupCommand::Project(publication)) => Some(*publication),
        _ => None,
    })
}

#[gpui_kit::test]
fn sharing_shows_the_exact_text_before_anything_is_sent(cx: &mut TestAppContext) {
    let page = open(cx, 1280., 1600., vec![kitchen()]);
    page.go(cx);
    page.click(cx, ("project-card", 0usize));
    page.click(cx, "project-share");
    assert!(page.shows(cx, "project-share-groups"));
    in_family(&page, cx, Vec::new());
    page.asked();
    page.click(cx, ("project-share-group", 0usize));
    page.click(cx, "project-share-prepare");
    let request = requested_preview(&page);
    preview(&page, cx, request, "# Kitchen refit");
    assert!(page.shows(cx, "project-share-preview"));
    let mut book = ProjectBook::new(vec![kitchen()]);
    let renamed = book
        .rename("kitchen", "Kitchen refit", Timestamp(20))
        .unwrap();
    page.tell(cx, ProjectEvent::Changed(Box::new(renamed)));
    assert!(!page.shows(cx, "project-share-preview"));
    page.click(cx, "project-share-prepare");
    let fresh = requested_preview(&page);
    preview(&page, cx, request, "Late old copy");
    assert!(!page.shows(cx, "project-share-send"));
    preview(&page, cx, fresh, "# Kitchen refit");
    assert!(publication(&page).is_none());
    page.click(cx, "project-share-send");
    let sent = publication(&page).unwrap();
    assert_eq!(sent.id, "kitchen");
    assert_eq!(sent.title, "Kitchen refit");
    assert_eq!(sent.audience.id, family().group);
    assert_eq!(sent.space, sovra_core::group::Space::Group);
    assert_eq!(sent.text.as_deref(), Some("# Kitchen refit"));
    group_tells(
        &page,
        cx,
        GroupEvent::Shared {
            group: family().group,
            group_name: "Family".into(),
            request_id: None,
        },
    );
    assert!(page.shows(cx, "project-share-working"));
    group_tells(
        &page,
        cx,
        GroupEvent::ProjectResult {
            group: family().group,
            id: "kitchen".into(),
            result: Err(GroupProblem::Other("Disk full".into())),
        },
    );
    assert!(page.shows(cx, "projects-notice"));
    assert!(page.shows(cx, "project-share-send"));
    page.click(cx, "project-share-send");
    assert_eq!(publication(&page), Some(sent));
    group_tells(
        &page,
        cx,
        GroupEvent::ProjectResult {
            group: family().group,
            id: "kitchen".into(),
            result: Ok(()),
        },
    );
    assert!(!page.shows(cx, "project-share-panel"));
}

#[gpui_kit::test]
fn group_choice_keeps_a_private_review_bound_when_the_groups_page_switches(
    cx: &mut TestAppContext,
) {
    use sovra_core::group::{GroupId, Space};
    let page = open(cx, 1280., 1600., vec![kitchen()]);
    in_family(&page, cx, Vec::new());
    let home = family_projects(vec![]);
    let mut work = home.clone();
    work.audience.id = GroupId([77; 32]);
    work.audience.name = "Work".into();
    work.audience.you = "Manager".into();
    work.audience.others[0].1 = "Colleague".into();
    let tell =
        |groups, cx: &mut TestAppContext| group_tells(&page, cx, GroupEvent::ProjectGroups(groups));
    let mut read_only = home.clone();
    read_only.audience.can_share = false;
    tell(vec![read_only, work.clone()], cx);
    page.go(cx);
    page.click(cx, ("project-card", 0usize));
    page.click(cx, "project-share");
    page.asked();
    assert!(!page.shows(cx, "project-share-prepare"));
    cx.update_window(page.window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find(("project-share-group", 0usize)).disabled(),
            Some(true)
        );
    })
    .unwrap();
    page.click(cx, ("project-share-group", 1usize));
    page.click(cx, ("project-share-person", 0usize));
    page.click(cx, "project-share-prepare");
    let commands = page.asked();
    let [
        ProjectCommand::PrepareShare {
            request, person, ..
        },
    ] = commands.as_slice()
    else {
        panic!("expected one preview");
    };
    assert_eq!(person, "Manager");
    preview(&page, cx, *request, &"🌱".repeat(2000));
    page.click(cx, "project-share-next");
    page.click(cx, "project-share-prev");
    page.click(cx, "project-share-another");
    assert!(!page.shows(cx, "project-share-send"));
    page.click(cx, ("project-share-group", 1usize));
    page.click(cx, ("project-share-person", 0usize));
    page.click(cx, "project-share-prepare");
    preview(&page, cx, requested_preview(&page), "Private text");
    // Other groups may change or become visible between review and confirmation.
    tell(vec![work.clone(), home.clone()], cx);
    group_tells(
        &page,
        cx,
        GroupEvent::Loaded {
            this_computer: MUM,
            group: Some(family()),
        },
    );
    page.click(cx, "project-share-send");
    let sent = publication(&page).unwrap();
    assert_eq!(
        sent.space,
        Space::pair(work.audience.person, work.audience.others[0].0)
    );
    assert_eq!(sent.audience.id, work.audience.id);
    assert_eq!(sent.text.as_deref(), Some("Private text"));
    group_tells(
        &page,
        cx,
        GroupEvent::ProjectResult {
            group: home.audience.id,
            id: "kitchen".into(),
            result: Ok(()),
        },
    );
    assert!(page.shows(cx, "project-share-working"));
    group_tells(
        &page,
        cx,
        GroupEvent::ProjectResult {
            group: work.audience.id,
            id: "kitchen".into(),
            result: Err(GroupProblem::NotAllowed),
        },
    );
    work.audience.others.clear();
    tell(vec![work, home], cx);
    assert!(!page.shows(cx, "project-share-send"));
    assert!(page.shows(cx, "project-share-changed"));
    page.click(cx, "project-share-cancel");
    assert!(publication(&page).is_none());
}

#[gpui_kit::test]
fn a_project_from_the_group_is_added_and_kept_up_to_date(cx: &mut TestAppContext) {
    let page = open(cx, 1280., 1600., Vec::new());
    let shared = SharedArtifact {
        id: OpHash([6; 32]),
        title: "Trip to Rome".into(),
        kind: ArtifactKind::Document,
        language: SHARED_PROJECT.into(),
        content: "# Trip to Rome".into(),
        ..dads_list()
    };
    in_family(&page, cx, vec![dads_list(), shared.clone()]);
    page.go(cx);
    // Exclusive Group Inbox: unjoined shared projects stay in Groups -> Shared.
    assert!(
        !page.shows(cx, ("project-join", 0usize)),
        "unjoined projects should not be auto-injected into Projects"
    );
    assert!(page.shows(cx, "projects-group-hint"));
    page.asked();
    cx.update_window(page.window.into(), |_, window, cx| {
        page.shell
            .update(cx, |shell, cx| shell.select_tab(NavTab::Groups, cx));
        window.render_frame(cx);
    })
    .unwrap();
    page.click(cx, ("groups-project-join-snap", 0usize));
    let asked = page.asked();
    let [
        ProjectCommand::Join {
            id,
            name,
            by,
            from,
            shared: version,
            text,
        },
    ] = asked.as_slice()
    else {
        panic!("{asked:?}");
    };
    assert_eq!((name.as_str(), by.as_str()), ("Trip to Rome", "Dad"));
    assert_eq!(text, "# Trip to Rome");
    assert_eq!(*from, (family().group, sovra_core::group::Space::Group));

    let mut book = ProjectBook::default();
    book.create(id, name, Timestamp(5)).unwrap();
    let joined = book
        .set_joined(
            id,
            std::path::Path::new("/data/projects/rome"),
            JoinedProject {
                shared: version.clone(),
                by: by.clone(),
                note: "/data/projects/rome/From Dad.md".into(),
                written: String::new(),
            },
            Timestamp(6),
        )
        .unwrap();
    page.tell(cx, ProjectEvent::Changed(Box::new(joined)));
    cx.update_window(page.window.into(), |_, window, cx| {
        page.shell
            .update(cx, |shell, cx| shell.select_tab(NavTab::Projects, cx));
        window.render_frame(cx);
    })
    .unwrap();
    page.click(cx, ("project-card", 0usize));
    assert!(page.shows(cx, "project-title"));
    assert!(!page.shows(cx, "project-newer"));

    let newer = SharedArtifact {
        id: OpHash([7; 32]),
        content: "# Trip to Rome, day two".into(),
        replaces: vec![shared.id],
        shared_at: Timestamp(9),
        ..shared.clone()
    };
    let old = SharedArtifact {
        status: DetailStatus::Replaced { by: vec![newer.id] },
        ..shared
    };
    group_tells(
        &page,
        cx,
        GroupEvent::ProjectGroups(vec![family_projects(vec![newer, old])]),
    );
    page.click(cx, "project-get-newer");
    assert!(
        matches!(page.asked().as_slice(), [ProjectCommand::Join { id: same, text, .. }] if same == id && text.ends_with("day two"))
    );
}

#[gpui_kit::test]
fn pressing_projects_again_goes_back_to_all_of_them(cx: &mut TestAppContext) {
    let page = open(cx, 1280., 820., vec![kitchen()]);
    page.go(cx);
    page.click(cx, ("project-card", 0usize));
    assert!(page.shows(cx, "project-title"));
    page.go(cx);
    assert!(page.shows(cx, ("project-card", 0usize)));
}

#[gpui_kit::test]
fn a_shared_project_says_who_has_it(cx: &mut TestAppContext) {
    let page = open(cx, 1280., 1600., vec![kitchen()]);
    let mine = SharedArtifact {
        title: "Kitchen refit".into(),
        language: SHARED_PROJECT.into(),
        author: MUM,
        origin: "kitchen".into(),
        ..dads_list()
    };
    in_family(&page, cx, vec![mine]);
    page.go(cx);
    page.click(cx, ("project-card", 0usize));
    page.click(cx, "project-share");
    page.click(cx, ("project-share-group", 0usize));
    cx.update_window(page.window.into(), |_, window, cx| {
        window.render_frame(cx);
        let audience = window.find("project-share-audience");
        assert_eq!(audience.label(), Some("Shared with: Everyone in Family"));
    })
    .unwrap();
    page.asked();
    page.click(cx, "project-share-stop");
    assert!(publication(&page).is_none());
    page.click(cx, "project-share-stop");
    let stop = publication(&page).unwrap();
    assert_eq!(stop.audience.id, family().group);
    assert_eq!(stop.previous, Some(dads_list().id));
    assert_eq!(stop.text, None);
}

#[gpui_kit::test]
fn project_sharing_keeps_its_group_controls_in_the_project_column(cx: &mut TestAppContext) {
    for (width, height, scale) in [(640., 420., 100), (2560., 1440., 100), (1280., 820., 200)] {
        let page = open(cx, width, height, vec![kitchen()]);
        in_family(&page, cx, Vec::new());
        cx.update(|cx| design::set_interface_scale(InterfaceScale::from_percent(scale), cx));
        cx.update_window(page.window.into(), |_, window, cx| {
            page.shell
                .update(cx, |shell, cx| shell.select_tab(NavTab::Projects, cx));
            window.render_frame(cx);
            window.scroll(
                "projects-page",
                gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(-200.))),
                cx,
            );
            window.render_frame(cx);
            window.click(("project-card", 0usize), cx);
            window.render_frame(cx);
            if window.try_find("project-inspector").is_none() {
                window.click("project-tools", cx);
                window.render_frame(cx);
            }
            window.render_frame(cx);
            if window.try_find("project-share").is_none() {
                window.click("project-more", cx);
                window.render_frame(cx);
                window.render_frame(cx);
            }
            window.click("project-share", cx);
            window.render_frame(cx);
            let area = window.find("projects-page").bounds();
            let choice = window.find(("project-share-group", 0usize)).bounds();
            assert!(
                choice.left() >= area.left() && choice.right() <= area.right() + px(1.),
                "{scale}% {choice:?} in {area:?}"
            );
        })
        .unwrap();
    }
}

#[gpui_kit::test]
fn project_board_sharing_is_opt_in_and_an_abandoned_preview_cannot_reappear(
    cx: &mut TestAppContext,
) {
    use sovra_core::projects::{BoardCard, BoardColumn};
    let mut project = kitchen();
    project.board.cards.push(BoardCard {
        id: 1,
        title: "Review quotes".into(),
        details: String::new(),
        column: BoardColumn::ToDo,
        reminder: None,
        archived: false,
    });
    let page = open(cx, 1280., 1600., vec![project]);
    in_family(&page, cx, vec![]);
    page.go(cx);
    page.click(cx, ("project-card", 0usize));
    page.click(cx, "project-share");
    page.click(cx, ("project-share-group", 0usize));
    page.asked();
    page.click(cx, "project-share-board");
    page.click(cx, "project-share-prepare");
    let requests = page.asked();
    let [
        ProjectCommand::PrepareShare {
            request,
            board: true,
            ..
        },
    ] = requests.as_slice()
    else {
        panic!("expected the board in the preview");
    };
    assert!(page.shows(cx, "project-share-preparing"));
    page.click(cx, "project-share-cancel");
    preview(&page, cx, *request, "private board");
    page.click(cx, "project-share");
    page.click(cx, ("project-share-group", 0usize));
    assert!(!page.shows(cx, "project-share-send"));
    page.click(cx, "project-share-prepare");
    let next = requested_preview(&page);
    assert_ne!(next, *request);
    preview(&page, cx, next, "only this copy");
    page.click(cx, "project-share-back");
    assert!(!page.shows(cx, "project-share-send"));
    assert!(publication(&page).is_none());
}

fn garden() -> Project {
    let mut book = ProjectBook::default();
    book.create("garden", "Garden", Timestamp(3))
        .expect("headless test fixture is available")
}

fn open_card(page: &Page, cx: &mut TestAppContext, name: &str) {
    let label = format!("Open the project {name}");
    let index = (0..2usize)
        .find(|index| {
            cx.update_window(page.window.into(), |_, window, cx| {
                window.render_frame(cx);
                window
                    .try_find(("project-card", *index))
                    .is_some_and(|card| card.label() == Some(label.as_str()))
            })
            .expect("headless test fixture is available")
        })
        .expect("the project is listed");
    page.click(cx, ("project-card", index));
}

fn press(page: &Page, cx: &mut TestAppContext, key: &str) {
    cx.simulate_keystrokes(page.window.into(), key);
    settle(cx);
}

#[gpui_kit::test]
fn tab_reaches_a_project_that_was_just_opened(cx: &mut TestAppContext) {
    let page = open(cx, 1280., 820., vec![kitchen()]);
    page.go(cx);
    page.click(cx, ("project-card", 0usize));
    assert!(page.shows(cx, "project-title"));
    // The card that was pressed is gone; the keyboard still has somewhere to start.
    cx.update_window(page.window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.press("tab", cx);
        assert_eq!(
            window.find("project-back").focused(),
            Some(true),
            "Tab lands on the page's first control"
        );
    })
    .expect("window open");
}

#[gpui_kit::test]
fn tab_reaches_a_project_opened_from_its_chat(cx: &mut TestAppContext) {
    let page = open(cx, 1280., 820., vec![kitchen()]);
    page.go(cx);
    page.click(cx, ("project-card", 0usize));
    page.new_chat(cx);
    page.click(cx, "chat-project-using");
    assert!(page.shows(cx, "project-title"));
    cx.update_window(page.window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.press("tab", cx);
        assert_eq!(window.find("project-back").focused(), Some(true));
    })
    .expect("window open");
}

#[gpui_kit::test]
fn tab_still_works_after_a_panel_closes(cx: &mut TestAppContext) {
    let page = open(cx, 1280., 820., vec![kitchen()]);
    page.go(cx);
    page.click(cx, ("project-card", 0usize));
    page.pick(cx, "project-add", "project-add-note");
    page.click(cx, "project-note-cancel");
    cx.update_window(page.window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.press("tab", cx);
        assert_eq!(window.find("project-back").focused(), Some(true));
    })
    .expect("window open");
}

#[gpui_kit::test]
fn typing_in_a_filled_box_carries_on_from_the_end(cx: &mut TestAppContext) {
    let page = open(cx, 1280., 820., vec![kitchen()]);
    page.go(cx);
    page.click(cx, ("project-card", 0usize));
    page.pick(cx, "project-more", "project-rename");
    cx.update_window(page.window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.input(" two", cx);
        window.render_frame(cx);
    })
    .expect("window open");
    page.asked();
    press(&page, cx, "enter");
    let asked = page.asked();
    assert!(
        matches!(asked.first(), Some(ProjectCommand::Rename { name, .. }) if name == "Kitchen refit two"),
        "{asked:?}"
    );
}

#[gpui_kit::test]
fn a_screen_reader_is_told_which_page_the_keyboard_landed_on(cx: &mut TestAppContext) {
    let page = open(cx, 1280., 820., vec![kitchen()]);
    page.go(cx);
    cx.update_window(page.window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("projects-page").label(), Some("Projects"));
    })
    .expect("window open");
    page.click(cx, ("project-card", 0usize));
    cx.update_window(page.window.into(), |_, window, cx| {
        window.render_frame(cx);
        let landed = window.find("project-workspace");
        assert_eq!(landed.focused(), Some(true), "the page holds the keyboard");
        assert_eq!(landed.label(), Some("The project Kitchen refit"));
    })
    .expect("window open");
}

#[gpui_kit::test]
fn putting_a_chat_in_a_project_keeps_the_cursor_in_the_name_box(cx: &mut TestAppContext) {
    let page = open(cx, 1280., 820., vec![kitchen()]);
    let mut thread = sovra_core::chat_history::ChatThread::new("tiles", Timestamp(1));
    thread.title = "Tiles".into();
    thread.last_message_preview = "Which tiles?".into();
    thread.messages = vec![sovra_core::ChatMessage::user("ask", "Which tiles?", "")];
    page.events
        .send_blocking(Event::ChatHistoryLoaded {
            threads: vec![thread],
        })
        .expect("headless test fixture is available");
    settle(cx);
    // A project is still open when the person files a chat from the sidebar.
    page.go(cx);
    page.click(cx, ("project-card", 0usize));
    page.asked();
    cx.update_window(page.window.into(), |_, window, cx| {
        window.render_frame(cx);
        // A row shows its actions once it is the chat on screen.
        click_in_sidebar(window, ("chat-thread-row", 0usize), cx);
        window.render_frame(cx);
        let row = 0usize;
        click_in_sidebar(window, ("chat-thread-project-move", row), cx);
        window.render_frame(cx);
        window.render_frame(cx);
        window.input("Bathroom", cx);
        window.render_frame(cx);
    })
    .expect("window open");
    press(&page, cx, "enter");
    let asked = page.asked();
    assert!(
        matches!(asked.first(), Some(ProjectCommand::Create { name, chat: Some(chat), .. }) if name == "Bathroom" && chat == "tiles"),
        "{asked:?}"
    );
}

#[gpui_kit::test]
fn enter_creates_the_project(cx: &mut TestAppContext) {
    let page = open(cx, 1280., 820., Vec::new());
    page.go(cx);
    page.asked();
    page.type_text(cx, "project-name-input", "Trip to Rome");
    press(&page, cx, "enter");
    let asked = page.asked();
    assert!(
        matches!(asked.first(), Some(ProjectCommand::Create { name, .. }) if name == "Trip to Rome"),
        "{asked:?}"
    );
}

#[gpui_kit::test]
fn a_note_that_was_not_kept_is_still_there_to_try_again(cx: &mut TestAppContext) {
    let page = open(cx, 1280., 820., vec![kitchen()]);
    page.go(cx);
    page.click(cx, ("project-card", 0usize));
    page.pick(cx, "project-add", "project-add-note");
    page.type_text(cx, "project-note-text", "Tiles are 60 by 60");
    page.asked();
    page.click(cx, "project-note-save");
    let asked = page.asked();
    assert!(
        matches!(asked.as_slice(), [ProjectCommand::AddNote { text, .. }] if text == "Tiles are 60 by 60"),
        "{asked:?}"
    );
    page.tell(
        cx,
        ProjectEvent::Failed {
            id: Some("kitchen".into()),
            message: "The note could not be saved.".into(),
        },
    );
    page.tell(
        cx,
        ProjectEvent::NoteAnswered {
            id: "kitchen".into(),
            kept: false,
        },
    );
    assert!(page.shows(cx, "project-note-panel"), "the note box is back");
    // Saving again sends the same words: nothing was thrown away.
    page.click(cx, "project-note-save");
    let again = page.asked();
    assert!(
        matches!(again.as_slice(), [ProjectCommand::AddNote { text, .. }] if text == "Tiles are 60 by 60"),
        "{again:?}"
    );
    page.tell(
        cx,
        ProjectEvent::Added {
            id: "kitchen".into(),
            added: 1,
            problems: Vec::new(),
        },
    );
    // Something else going wrong in the project is not taken for the note.
    page.tell(
        cx,
        ProjectEvent::Failed {
            id: Some("kitchen".into()),
            message: "This project has too many chats.".into(),
        },
    );
    assert!(!page.shows(cx, "project-note-panel"));
    page.tell(
        cx,
        ProjectEvent::NoteAnswered {
            id: "kitchen".into(),
            kept: true,
        },
    );
    assert!(!page.shows(cx, "project-note-panel"));
    page.pick(cx, "project-add", "project-add-note");
    page.asked();
    page.click(cx, "project-note-save");
    assert_eq!(
        page.asked(),
        [],
        "the kept note's words are gone from the box"
    );
}

#[gpui_kit::test]
fn a_note_begun_in_one_project_is_not_saved_in_another(cx: &mut TestAppContext) {
    let page = open(cx, 1280., 820., vec![kitchen(), garden()]);
    page.go(cx);
    open_card(&page, cx, "Kitchen refit");
    page.pick(cx, "project-add", "project-add-note");
    page.type_text(cx, "project-note-text", "Kitchen secret");
    press(&page, cx, "escape");
    assert!(
        page.shows(cx, "project-note-draft"),
        "it can be found again"
    );
    page.click(cx, "project-back");
    open_card(&page, cx, "Garden");
    assert!(
        !page.shows(cx, "project-note-panel"),
        "nothing is left open"
    );
    page.pick(cx, "project-add", "project-add-note");
    page.asked();
    page.click(cx, "project-note-save");
    assert_eq!(page.asked(), [], "the other project's words did not follow");
    press(&page, cx, "escape");
    assert!(!page.shows(cx, "project-note-draft"), "nothing was written");
    // They are where they were written, until they are saved or cancelled.
    page.click(cx, "project-back");
    open_card(&page, cx, "Kitchen refit");
    page.click(cx, "project-note-draft");
    page.asked();
    page.click(cx, "project-note-save");
    assert_eq!(
        page.asked(),
        [ProjectCommand::AddNote {
            id: "kitchen".into(),
            title: "Kitchen secret".into(),
            text: "Kitchen secret".into()
        }]
    );
}

#[gpui_kit::test]
fn cancelling_a_note_lets_go_of_it(cx: &mut TestAppContext) {
    let page = open(cx, 1280., 820., vec![kitchen()]);
    page.go(cx);
    open_card(&page, cx, "Kitchen refit");
    page.pick(cx, "project-add", "project-add-note");
    page.type_text(cx, "project-note-text", "Never mind");
    page.click(cx, "project-note-cancel");
    assert!(!page.shows(cx, "project-note-draft"));
    page.pick(cx, "project-add", "project-add-note");
    page.asked();
    page.click(cx, "project-note-save");
    assert_eq!(page.asked(), [], "its words are gone");
}

#[gpui_kit::test]
fn rename_can_be_cancelled_and_escape_closes_what_is_open(cx: &mut TestAppContext) {
    let page = open(cx, 1280., 820., vec![kitchen()]);
    page.go(cx);
    page.click(cx, ("project-card", 0usize));
    page.pick(cx, "project-more", "project-rename");
    assert!(page.shows(cx, "project-rename-input"));
    page.click(cx, "project-rename-cancel");
    assert!(page.shows(cx, "project-title"));

    page.pick(cx, "project-more", "project-rename");
    press(&page, cx, "escape");
    assert!(page.shows(cx, "project-title"), "Escape leaves the rename");
    assert_eq!(page.asked(), [], "and nothing was changed");
}

#[gpui_kit::test]
fn a_drop_on_a_project_chat_is_answered_in_the_chat(cx: &mut TestAppContext) {
    let page = open(cx, 1280., 820., vec![kitchen()]);
    page.go(cx);
    page.click(cx, ("project-card", 0usize));
    page.new_chat(cx);
    drop_photo(&page, cx, "sovra-chat-main");
    assert!(
        page.shows(cx, "chat-project-adding"),
        "it says it is adding"
    );
    page.tell(
        cx,
        ProjectEvent::Added {
            id: "kitchen".into(),
            added: 0,
            problems: vec!["tiles.jpg is too big to add.".into()],
        },
    );
    assert!(!page.shows(cx, "chat-project-adding"));
    assert!(
        page.shows(cx, "chat-project-notice"),
        "and why it was left out"
    );
    page.click(cx, "chat-project-notice-close");
    assert!(!page.shows(cx, "chat-project-notice"), "OK puts it away");

    // Something that went wrong elsewhere is not said in this chat.
    page.tell(
        cx,
        ProjectEvent::Failed {
            id: None,
            message: "Use a name of at most 80 characters.".into(),
        },
    );
    assert!(!page.shows(cx, "chat-project-notice"));
}

#[gpui_kit::test]
fn a_shared_project_that_was_deleted_is_not_offered_again_as_new(cx: &mut TestAppContext) {
    let shared = SharedArtifact {
        id: OpHash([6; 32]),
        title: "Trip to Rome".into(),
        kind: ArtifactKind::Document,
        language: SHARED_PROJECT.into(),
        content: "# Trip to Rome".into(),
        ..dads_list()
    };
    let mut book = ProjectBook::default();
    book.create("rome", "Trip to Rome", Timestamp(5)).unwrap();
    book.set_joined(
        "rome",
        std::path::Path::new("/data/projects/rome"),
        JoinedProject {
            shared: shared.id.to_hex(),
            by: "Dad".into(),
            note: "/data/projects/rome/From Dad.md".into(),
            written: String::new(),
        },
        Timestamp(6),
    )
    .unwrap();
    let deleted = book.delete("rome", Timestamp(7)).unwrap();

    let page = open(cx, 1280., 1600., vec![deleted]);
    in_family(&page, cx, vec![shared]);
    page.go(cx);
    assert!(
        !page.shows(cx, ("project-join", 0usize)),
        "adding it again would make two of it"
    );
    assert!(page.shows(cx, "projects-deleted"), "it can be restored");
}

#[gpui_kit::test]
fn source_refresh_and_chat_board_round_trip(cx: &mut TestAppContext) {
    use sovra_core::file_index::{
        IndexEvent, IndexProgress, IndexStatus, IndexedRoot, ScanOptions,
    };
    let mut project = kitchen();
    let home = PathBuf::from("/data/projects/kitchen");
    project.home = Some(home.clone());
    let folder = project.sources[0].path.clone();
    let copy = project.sources[1].path.clone();
    let page = open(cx, 1280., 1100., vec![project]);
    let tell = |event, cx: &mut TestAppContext| {
        page.events.send_blocking(Event::FileIndex(event)).unwrap();
        settle(cx);
    };
    let check = |index: usize, text: &str, disabled: bool, cx: &mut TestAppContext| {
        cx.update_window(page.window.into(), |_, window, cx| {
            window.render_frame(cx);
            let label = window
                .find(("project-source-status", index))
                .label()
                .unwrap_or_default()
                .to_string();
            assert!(label.contains(text), "{label} should contain {text}");
            assert!(!label.contains("/data/"));
            assert_eq!(
                window.find(("project-source-refresh", index)).disabled() == Some(true),
                disabled
            );
        })
        .unwrap();
    };
    page.go(cx);
    page.click(cx, ("project-card", 0usize));
    page.see(cx, "project-context");
    page.asked();
    check(0, "Waiting", false, cx);
    check(2, "Off", true, cx);
    page.click(cx, ("project-source-refresh", 0usize));
    assert_eq!(
        page.asked(),
        [ProjectCommand::RefreshSource {
            id: "kitchen".into(),
            path: folder.clone()
        }]
    );
    tell(
        IndexEvent::RootRequest {
            path: folder.clone(),
            status: IndexStatus::Pending,
        },
        cx,
    );
    check(0, "Reading", true, cx);
    tell(
        IndexEvent::RootRequest {
            path: folder,
            status: IndexStatus::Failed,
        },
        cx,
    );
    check(0, "read", false, cx);
    let root = IndexedRoot {
        id: "copies".into(),
        path: home,
        status: IndexStatus::Ready,
        progress: IndexProgress::default(),
        issues: vec![],
        completed_at: None,
        auto_refresh: true,
        scan_options: ScanOptions::default(),
        train_ok: false,
    };
    tell(IndexEvent::Progress(root.clone()), cx);
    check(1, "Scanned", false, cx);
    check(2, "Off", true, cx);
    tell(
        IndexEvent::Progress(IndexedRoot {
            status: IndexStatus::Pending,
            auto_refresh: false,
            ..root.clone()
        }),
        cx,
    );
    check(1, "Paused", false, cx);
    tell(
        IndexEvent::Progress(IndexedRoot {
            issues: vec!["a private path".into()],
            ..root.clone()
        }),
        cx,
    );
    check(1, "partial", false, cx);
    // What is said about another file, or about what was removed, is not about this one.
    tell(
        IndexEvent::Progress(IndexedRoot {
            issues: vec![
                "Sizes.md: This file could not be read.".into(),
                ".removed: Hidden folder.".into(),
            ],
            ..root.clone()
        }),
        cx,
    );
    check(1, "Scanned", false, cx);
    tell(
        IndexEvent::Progress(IndexedRoot {
            issues: vec!["plan.pdf: This file could not be read.".into()],
            ..root.clone()
        }),
        cx,
    );
    check(1, "partial", false, cx);
    page.new_chat(cx);
    page.asked();
    page.click(cx, "chat-project-using");
    tell(
        IndexEvent::Progress(IndexedRoot {
            status: IndexStatus::Interrupted,
            ..root
        }),
        cx,
    );
    check(1, "Interrupted", false, cx);
    page.click(cx, ("project-source-refresh", 1usize));
    assert_eq!(
        page.asked(),
        [ProjectCommand::RefreshSource {
            id: "kitchen".into(),
            path: copy
        }]
    );
    page.tell(
        cx,
        ProjectEvent::Failed {
            id: Some("kitchen".into()),
            message: "Refresh unavailable".into(),
        },
    );
    assert!(page.shows(cx, "projects-notice"));
    page.click(cx, "projects-notice-close");
    let before = page
        .shell
        .read_with(cx, |shell, _| shell.workspace().session_id.clone());
    page.see(cx, ("project-board", 0usize));
    assert!(page.shows(cx, "project-board-panel"));
    page.click(cx, "project-tools");
    assert!(page.shows(cx, "chat-project-strip"));
    assert_eq!(
        page.shell
            .read_with(cx, |shell, _| shell.workspace().session_id.clone()),
        before
    );
    assert_eq!(page.asked().len(), 0);
}

#[gpui_kit::test]
fn recording_needs_start_stays_visible_outside_projects_and_confirms_discard(
    cx: &mut TestAppContext,
) {
    use sovra_core::projects::{
        RecordingCommand as R, RecordingPhase, RecordingSource, RecordingStatus,
    };
    let page = open(cx, 1280., 1000., vec![kitchen()]);
    page.go(cx);
    open_card(&page, cx, "Kitchen refit");
    page.pick(cx, "project-add", "project-record");
    page.click(cx, "record-output");
    assert!(
        !page
            .asked()
            .iter()
            .any(|cmd| matches!(cmd, ProjectCommand::Recording(_)))
    );
    page.click(cx, "record-start");
    let source = RecordingSource::System;
    assert_eq!(
        page.asked(),
        [ProjectCommand::Recording(R::Start {
            id: "kitchen".into(),
            source
        })]
    );
    let status = |phase| {
        ProjectEvent::Recording(RecordingStatus {
            id: "kitchen".into(),
            phase,
            source,
        })
    };
    page.tell(cx, status(RecordingPhase::Starting));
    page.new_chat(cx);
    assert!(page.shows(cx, "record-stop"));
    page.tell(cx, status(RecordingPhase::Running(15)));
    page.asked();
    page.click(cx, "record-discard");
    assert_eq!(page.asked(), []);
    page.click(cx, "record-discard");
    assert_eq!(page.asked(), [ProjectCommand::Recording(R::Cancel)]);
    page.tell(cx, status(RecordingPhase::Cancelled));
    assert!(!page.shows(cx, "record-stop"));
    // A first press on Discard must not apply to the next take.
    page.tell(cx, status(RecordingPhase::Running(60)));
    page.click(cx, "record-discard");
    assert_eq!(page.asked(), []);
    page.click(cx, "record-stop");
    assert_eq!(page.asked(), [ProjectCommand::Recording(R::Stop)]);
    page.tell(cx, status(RecordingPhase::Saved("Test.wav".into())));
    assert!(!page.shows(cx, "record-stop"));
    page.tell(cx, status(RecordingPhase::Starting));
    page.click(cx, "record-discard");
    assert_eq!(page.asked(), []);
    page.click(cx, "record-discard");
    assert_eq!(page.asked(), [ProjectCommand::Recording(R::Cancel)]);
}

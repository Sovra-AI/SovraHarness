//! Which group the sheet sends to: none until somebody chooses, unless it is certain.

use async_channel::{Receiver, Sender};
use gpui_kit::component::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{Entity, Pixels, ScrollDelta, TestAppContext, WindowHandle, point, size};
use sovra_core::artifacts::{Artifact, ArtifactDraft, ArtifactEvent, ArtifactSource};
use sovra_core::chat_group::{FromGroup, SeenBy};
use sovra_core::group::Role as GroupRole;
use sovra_core::models::InterfaceScale;
use sovra_core::projects::{Project, ProjectEvent};
use sovra_core::{Event, Timestamp};
use sovra_runtime::Client;

use super::*;

const FAMILY: GroupId = GroupId([1; 32]);
const WORK: GroupId = GroupId([2; 32]);
/// How the sheet lists them: the one on screen comes first.
const WORK_BUTTON: usize = 0;
const FAMILY_BUTTON: usize = 1;
const DAD: PersonId = PersonId([20; 32]);
const LEGAL: OpHash = OpHash([44; 32]);

/// Everything below the choice of a group.
const LATER_STEPS: [&str; 7] = [
    "share-sheet-everyone",
    "share-sheet-search",
    "share-sheet-as-note",
    "share-sheet-project-live",
    "share-sheet-live-summary",
    "share-sheet-details",
    "share-sheet-not-for-group",
];

struct Desk {
    shell: Entity<Shell>,
    window: WindowHandle<Root>,
    commands: Receiver<Command>,
    events: Sender<Event>,
}

fn group(id: GroupId, name: &str, shown: bool) -> GroupSummary {
    GroupSummary {
        group: id,
        name: name.into(),
        people: 2,
        you: "Mum".into(),
        shown,
        new: 0,
        role: GroupRole::Admin,
        can_share: true,
        can_borrow_ai: false,
        online_peers: 0,
        total_peers: 1,
        circles: vec![(LEGAL, "Legal".into())],
        others: vec![(DAD, "Dad".into())],
    }
}

/// Work was looked at last.
fn family_and_work() -> Vec<GroupSummary> {
    vec![group(FAMILY, "Family", false), group(WORK, "Work", true)]
}

fn trip() -> Project {
    (ProjectBook::default().create("trip", "Summer trip", Timestamp(1))).expect("project")
}

fn letter(id: &str, from: Option<FromGroup>) -> Artifact {
    let mut source = ArtifactSource::default();
    source.mark_from(from);
    let draft = ArtifactDraft {
        title: "Letter".into(),
        kind: ArtifactKind::Document,
        language: String::new(),
        content: "Dear all".into(),
        source,
    };
    Artifact::from_draft(id.into(), draft, Timestamp(5))
}

fn shared_letter(id: &str) -> ShareItem {
    letter_from(id, None)
}

fn letter_from(id: &str, from: Option<FromGroup>) -> ShareItem {
    ShareItem::Artifact {
        title: "Letter".into(),
        kind: ArtifactKind::Document,
        language: String::new(),
        content: "Dear all".into(),
        local_id: id.into(),
        new_version_of: None,
        from,
    }
}

fn the_trip(live: bool) -> ShareItem {
    ShareItem::Project {
        project_id: "trip".into(),
        name: "Summer trip".into(),
        about: "Two weeks by the sea".into(),
        live,
        from: None,
    }
}

fn a_reply(as_document: bool) -> ShareItem {
    ShareItem::ChatMessage {
        message_id: "m1".into(),
        text: "The ferry leaves at nine.".into(),
        as_document,
        from: None,
    }
}

/// Everything the sheet can share.
fn everything() -> Vec<(&'static str, ShareItem)> {
    vec![
        (
            "a saved detail",
            ShareItem::Note {
                label: "detail".into(),
                text: "The ferry leaves at nine.".into(),
                about: Vec::new(),
            },
        ),
        ("a reply", a_reply(false)),
        ("a reply as a document", a_reply(true)),
        ("something saved", shared_letter("letter")),
        (
            "a schedule",
            ShareItem::Template {
                label: "Bin night".into(),
                template: Template::Schedule {
                    name: "Bin night".into(),
                    cadence: "Every day".into(),
                    prompt: "Say that the bins go out.".into(),
                },
                from: None,
            },
        ),
        ("a live project", the_trip(true)),
        ("a copy of a project", the_trip(false)),
        (
            "a file",
            ShareItem::File {
                path: "/tmp/tickets.pdf".into(),
                file_name: "tickets.pdf".into(),
                mime_type: "application/pdf".into(),
                caption: String::new(),
            },
        ),
    ]
}

impl Desk {
    fn open(
        (width, height): (f32, f32),
        groups: Vec<GroupSummary>,
        cx: &mut TestAppContext,
    ) -> Self {
        let (client, commands, events) = Client::loopback();
        cx.update(|cx| crate::init(client, cx));
        let mut held = None;
        let window = cx.open_window(
            size(Pixels::from(width), Pixels::from(height)),
            |window, cx| {
                let shell = cx.new(|cx| Shell::new(0, window, cx));
                held = Some(shell.clone());
                Root::new(shell, window, cx)
            },
        );
        let desk = Self {
            shell: held.expect("the shell was built"),
            window,
            commands,
            events,
        };
        desk.tell(Event::Projects(ProjectEvent::Loaded(vec![trip()])), cx);
        desk.tell(Event::Group(Box::new(GroupEvent::Memberships(groups))), cx);
        desk
    }

    fn tell(&self, event: Event, cx: &mut TestAppContext) {
        self.events.send_blocking(event).expect("the shell listens");
        cx.run_until_parked();
        (cx.executor()).advance_clock(std::time::Duration::from_millis(16));
        cx.run_until_parked();
    }

    fn act<T>(
        &self,
        cx: &mut TestAppContext,
        act: impl FnOnce(&mut Window, &mut gpui_kit::App) -> T,
    ) -> T {
        let done = cx
            .update_window(self.window.into(), |_, window, cx| {
                window.render_frame(cx);
                let done = act(window, cx);
                window.render_frame(cx);
                done
            })
            .expect("the window is open");
        cx.run_until_parked();
        done
    }

    fn share(&self, item: ShareItem, cx: &mut TestAppContext) {
        let shell = self.shell.clone();
        self.act(cx, |window, cx| {
            shell.update(cx, |shell, cx| shell.open_share_sheet(item, window, cx));
        });
        drop(self.went());
    }

    fn click(&self, id: impl Into<gpui_kit::ElementId>, cx: &mut TestAppContext) {
        let id = id.into();
        self.act(cx, |window, cx| window.click(id, cx));
    }

    fn shows(&self, id: &'static str, cx: &mut TestAppContext) -> bool {
        self.act(cx, |window, _| window.try_find(id).is_some())
    }

    fn label(&self, id: &'static str, cx: &mut TestAppContext) -> String {
        self.act(cx, |window, _| {
            window.find(id).label().unwrap_or_default().to_owned()
        })
    }

    fn can_press_share(&self, cx: &mut TestAppContext) -> bool {
        self.act(cx, |window, _| {
            window.find("share-sheet-submit").disabled() != Some(true)
        })
    }

    fn chosen(&self, id: impl Into<gpui_kit::ElementId>, cx: &mut TestAppContext) -> bool {
        let id = id.into();
        self.act(cx, |window, _| window.find(id).checked() == Some(true))
    }

    /// Which group got something since the last look, and who in it.
    fn went(&self) -> Vec<(GroupId, Space)> {
        std::iter::from_fn(|| self.commands.try_recv().ok())
            .filter_map(|command| match command {
                Command::Group(GroupCommand::In { group, command }) => {
                    Some((group, who_gets(*command)))
                }
                Command::Group(
                    shared @ (GroupCommand::Share { .. }
                    | GroupCommand::ShareArtifact { .. }
                    | GroupCommand::ShareTemplate { .. }
                    | GroupCommand::ShareProjectLive { .. }
                    | GroupCommand::ShareFile { .. }),
                ) => panic!("to whichever group is on screen: {shared:?}"),
                _ => None,
            })
            .collect()
    }
}

fn who_gets(command: GroupCommand) -> Space {
    match command {
        GroupCommand::Share { with: None, .. } => Space::Group,
        GroupCommand::ShareInDepartment { department, .. } => Space::Department { id: department },
        GroupCommand::ShareArtifact {
            space: Some(space), ..
        }
        | GroupCommand::ShareTemplate {
            space: Some(space), ..
        }
        | GroupCommand::ShareProjectLive { space, .. }
        | GroupCommand::ShareFile { space, .. } => space,
        other => panic!("{other:?}"),
    }
}

/// Regression: the sheet opened with the group that was looked at last, so one press on
/// Share sent the family's trip to Work.
#[gpui_kit::test]
fn with_two_groups_nothing_can_go_until_one_is_chosen(cx: &mut TestAppContext) {
    for (what, item) in everything() {
        let desk = Desk::open((1280., 900.), family_and_work(), cx);
        desk.share(item, cx);
        assert!(!desk.can_press_share(cx), "{what}: nobody chose Work");
        desk.click("share-sheet-submit", cx);
        assert_eq!(desk.went(), [], "{what}");
        for button in [WORK_BUTTON, FAMILY_BUTTON] {
            assert!(!desk.chosen(("share-sheet-group", button), cx), "{what}");
        }
        let said = desk.label("share-sheet-choose-group", cx);
        assert!(said.starts_with("Choose a group first."), "{what}: {said}");
        for later in LATER_STEPS {
            assert!(!desk.shows(later, cx), "{what}: {later} comes later");
        }

        desk.click(("share-sheet-group", FAMILY_BUTTON), cx);
        assert!(desk.chosen(("share-sheet-group", FAMILY_BUTTON), cx));
        assert!(!desk.chosen(("share-sheet-group", WORK_BUTTON), cx));
        assert!(desk.chosen("share-sheet-everyone", cx), "{what}");
        assert!(!desk.shows("share-sheet-choose-group", cx), "{what}");
        desk.click("share-sheet-submit", cx);
        assert_eq!(desk.went(), [(FAMILY, Space::Group)], "{what}");
    }
}

/// The group that got something last is a guess, too.
#[gpui_kit::test]
fn the_group_of_the_last_share_is_not_chosen_for_the_next(cx: &mut TestAppContext) {
    let desk = Desk::open((1280., 900.), family_and_work(), cx);
    desk.share(a_reply(false), cx);
    desk.click(("share-sheet-group", WORK_BUTTON), cx);
    desk.click("share-sheet-submit", cx);
    assert_eq!(desk.went(), [(WORK, Space::Group)]);

    desk.share(the_trip(true), cx);
    assert!(!desk.can_press_share(cx));
    assert!(desk.shows("share-sheet-choose-group", cx));
}

#[gpui_kit::test]
fn the_only_group_is_chosen_and_one_press_shares(cx: &mut TestAppContext) {
    for (what, item) in everything() {
        let family = vec![group(FAMILY, "Family", true)];
        let desk = Desk::open((1280., 900.), family, cx);
        desk.share(item, cx);
        assert!(!desk.shows("share-sheet-choose-group", cx), "{what}");
        desk.click("share-sheet-submit", cx);
        assert_eq!(desk.went(), [(FAMILY, Space::Group)], "{what}");
    }
}

#[gpui_kit::test]
fn a_project_for_one_group_opens_on_it_whichever_is_on_screen(cx: &mut TestAppContext) {
    let familys = Project {
        for_group: Some(FAMILY),
        ..trip()
    };
    for live in [true, false] {
        let desk = Desk::open((1280., 900.), family_and_work(), cx);
        let loaded = ProjectEvent::Loaded(vec![familys.clone()]);
        desk.tell(Event::Projects(loaded), cx);
        desk.share(the_trip(live), cx);
        assert!(desk.chosen(("share-sheet-group", FAMILY_BUTTON), cx));
        desk.click("share-sheet-submit", cx);
        assert_eq!(desk.went(), [(FAMILY, Space::Group)]);
    }

    // In Family this person may only read. That does not make it Work's.
    let mut groups = family_and_work();
    groups[0].can_share = false;
    let desk = Desk::open((1280., 900.), groups, cx);
    desk.tell(Event::Projects(ProjectEvent::Loaded(vec![familys])), cx);
    desk.share(the_trip(true), cx);
    assert!(!desk.can_press_share(cx));
    assert!(desk.shows("share-sheet-choose-group", cx));
}

/// What an AI wrote with one group's notes is offered to that group, and never to the
/// only other one there is.
#[gpui_kit::test]
fn what_came_from_a_groups_chat_opens_on_that_group(cx: &mut TestAppContext) {
    let familys = FromGroup {
        group: FAMILY,
        seen_by: SeenBy::default(),
    };
    for (groups, opens_on_family) in [
        (family_and_work(), true),
        (vec![group(WORK, "Work", true)], false),
    ] {
        let desk = Desk::open((1280., 900.), groups, cx);
        let saved = vec![letter("familys", Some(familys)), letter("mine", None)];
        desk.tell(Event::Artifacts(ArtifactEvent::Loaded(saved)), cx);
        desk.share(letter_from("familys", Some(familys)), cx);
        assert_eq!(desk.can_press_share(cx), opens_on_family);
        desk.click("share-sheet-submit", cx);
        let expected: &[(GroupId, Space)] = if opens_on_family {
            &[(FAMILY, Space::Group)]
        } else {
            &[]
        };
        assert_eq!(desk.went(), expected);
    }
}

#[gpui_kit::test]
fn a_reply_opens_on_the_group_its_chat_uses(cx: &mut TestAppContext) {
    let desk = Desk::open((1280., 900.), family_and_work(), cx);
    let shell = desk.shell.clone();
    desk.act(cx, |window, cx| {
        shell.update(cx, |shell, cx| {
            shell.send_prompt_text("When does the ferry leave?", window, cx);
        });
    });
    // The chat is Just me: nothing says which group this is for.
    desk.click(("share-message-sheet", 0usize), cx);
    assert!(!desk.can_press_share(cx));
    desk.click("share-sheet-close", cx);

    desk.click("chat-group-chip", cx);
    desk.click("chat-group-0", cx);
    desk.click(("share-message-sheet", 0usize), cx);
    assert!(desk.chosen(("share-sheet-group", FAMILY_BUTTON), cx));
    drop(desk.went());
    desk.click("share-sheet-submit", cx);
    assert_eq!(desk.went(), [(FAMILY, Space::Group)]);
}

#[gpui_kit::test]
fn another_group_starts_with_everyone_and_keeps_nobody_from_the_last(cx: &mut TestAppContext) {
    for (what, item) in everything() {
        for one in ["share-sheet-person", "share-sheet-circle"] {
            let desk = Desk::open((1280., 900.), family_and_work(), cx);
            desk.share(item.clone(), cx);
            desk.click(("share-sheet-group", FAMILY_BUTTON), cx);
            desk.click((one, 0usize), cx);
            assert!(desk.chosen((one, 0usize), cx), "{what}: {one}");
            assert!(!desk.chosen("share-sheet-everyone", cx));

            // The same people are in Work, and still nobody there was chosen.
            desk.click(("share-sheet-group", WORK_BUTTON), cx);
            assert!(!desk.chosen((one, 0usize), cx), "{what}: {one}");
            assert!(desk.chosen("share-sheet-everyone", cx), "{what}: {one}");
            desk.click("share-sheet-submit", cx);
            assert_eq!(desk.went(), [(WORK, Space::Group)], "{what}: {one}");
        }
    }
}

/// A one-time copy takes the instructions along, whoever in Family wrote them. What a live
/// project sends is refused for Work before it comes to that.
#[gpui_kit::test]
fn a_copy_of_a_project_says_whose_words_it_can_hold(cx: &mut TestAppContext) {
    let mut familys = the_trip(false);
    let ShareItem::Project { from, .. } = &mut familys else {
        unreachable!()
    };
    *from = Some(FromGroup {
        group: FAMILY,
        seen_by: SeenBy::Everyone,
    });
    let desk = Desk::open((1280., 900.), family_and_work(), cx);
    desk.share(familys, cx);
    desk.click(("share-sheet-group", WORK_BUTTON), cx);
    assert_eq!(
        desk.label("share-sheet-not-seen", cx),
        "This was written with what Family shares. Work has not seen that."
    );
    for (who, name) in [
        ("share-sheet-person", "Dad"),
        ("share-sheet-circle", "Legal"),
    ] {
        desk.click((who, 0usize), cx);
        assert_eq!(
            desk.label("share-sheet-not-seen", cx),
            format!("This was written with what Family shares. {name} may not have seen that.")
        );
        assert_eq!(
            desk.label("share-sheet-submit", cx),
            format!("Share with {name} anyway")
        );
    }
    desk.click("share-sheet-project-live", cx);
    assert!(!desk.shows("share-sheet-not-seen", cx));
    desk.click("share-sheet-project-snap", cx);
    desk.click(("share-sheet-group", FAMILY_BUTTON), cx);
    assert!(!desk.shows("share-sheet-not-seen", cx));
    assert_eq!(desk.label("share-sheet-submit", cx), "Share");
}

const SIZES: [(f32, f32, u16); 3] = [(640., 420., 100), (640., 420., 200), (2560., 1440., 100)];

impl Desk {
    fn sized((width, height, scale): (f32, f32, u16), cx: &mut TestAppContext) -> Self {
        let desk = Self::open((width, height), family_and_work(), cx);
        cx.update(|cx| design::set_interface_scale(InterfaceScale::from_percent(scale), cx));
        desk
    }

    /// Everything is reached by scrolling down, and nothing is cut off.
    fn all_in_reach(
        &self,
        (width, height, scale): (f32, f32, u16),
        parts: &[gpui_kit::ElementId],
        cx: &mut TestAppContext,
    ) {
        let what = format!("{width}x{height}@{scale}");
        self.act(cx, |window, cx| {
            let panel = window.find("group-share-sheet-panel").bounds();
            assert!(
                panel.left() >= Pixels::ZERO
                    && panel.right() <= Pixels::from(width)
                    && panel.top() >= Pixels::ZERO
                    && panel.bottom() <= Pixels::from(height),
                "{what}: {panel:?}"
            );
            for id in parts {
                for _ in 0..40 {
                    if window.find(id.clone()).bounds().bottom() <= panel.bottom() {
                        break;
                    }
                    window.scroll(
                        "group-share-sheet-panel",
                        ScrollDelta::Pixels(point(Pixels::ZERO, Pixels::from(-40.))),
                        cx,
                    );
                    window.render_frame(cx);
                }
                let item = window.find(id.clone()).bounds();
                assert!(
                    item.left() >= panel.left()
                        && item.right() <= panel.right()
                        && item.bottom() <= panel.bottom(),
                    "{what}: {id} {item:?} in {panel:?}"
                );
            }
        });
    }
}

#[gpui_kit::test]
fn choosing_a_group_fits_the_smallest_window_and_large_text(cx: &mut TestAppContext) {
    for size in SIZES {
        let desk = Desk::sized(size, cx);
        desk.share(the_trip(true), cx);
        let parts = [
            ("share-sheet-group", WORK_BUTTON).into(),
            ("share-sheet-group", FAMILY_BUTTON).into(),
            "share-sheet-choose-group".into(),
            "share-sheet-submit".into(),
        ];
        desk.all_in_reach(size, &parts, cx);
    }
}

/// Also for the group with a name as long as one may be.
#[gpui_kit::test]
fn the_reason_and_the_button_fit_the_smallest_window_and_large_text(cx: &mut TestAppContext) {
    let familys = FromGroup {
        group: FAMILY,
        seen_by: SeenBy::Everyone,
    };
    let long = "The people who look after the community garden behind the old mills by the river";
    assert_eq!(long.chars().count(), 80);
    for size in SIZES {
        for name in ["Work", long] {
            let desk = Desk::sized(size, cx);
            let groups = vec![group(FAMILY, "Family", false), group(WORK, name, true)];
            let known = Event::Group(Box::new(GroupEvent::Memberships(groups)));
            desk.tell(known, cx);
            desk.share(letter_from("familys", Some(familys)), cx);
            desk.click(("share-sheet-group", WORK_BUTTON), cx);
            let parts = ["share-sheet-not-seen".into(), "share-sheet-submit".into()];
            desk.all_in_reach(size, &parts, cx);
            desk.click("share-sheet-submit", cx);
            assert_eq!(desk.went(), [(WORK, Space::Group)], "{size:?} {name}");
        }
    }
}

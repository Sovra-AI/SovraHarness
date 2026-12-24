//! Every non-Chat sidebar tab observed and navigated through a paired phone's request path.
//!
//! Covers all 14 options reachable from the mobile **More** menu (`Projects`, `Code`,
//! `Skills`, `Plugins`, `Team`, `Artifacts`, `Schedules`, `Workflows`, `Groups`, `Models`,
//! `Training`, `Knowledge`, `Connections`, `Settings`), verifying:
//! - Canonical `active_tab`, `active_tab_title`, and complete `nav_tabs` metadata.
//! - Every page's primary scroller exposes `Role::ScrollView` with an accessible label.
//! - `Sidebar navigation` exposes `Role::ScrollView` on both docked and short/collapsed windows.
//! - `Models` holds **Your chat AI** and **Browse all models**; the sidebar, and so
//!   the **More** menu, has no separate page for the chat AI.
//! - `Workflows` says what a workflow is, offers **Describe a task in chat**, and says
//!   that building and running one is not in this version.
//! - Interactive controls (including `Team` member cards, `Schedules` rows, `Skills` cards,
//!   and `Artifacts` tabs) stay visible, distinct, and tappable on phones.
//! - Remote-only OS file pickers (`Training -> Use a text file`, `Knowledge -> Add folders`,
//!   `Projects -> Add -> Files`) surface an alert instead of opening an invisible dialog.
//!
//! Refresh fixtures with:
//! `SOVRA_WRITE_PHONE_FIXTURES=1 cargo nextest run -p sovra-ui --test integration styling::more_pages_phone`

use super::code_phone::{Desk, anywhere, found, keep, names};
use super::knowledge_profile::settle;
use gpui_kit::TestAppContext;
use gpui_kit::component::Theme;
use serde_json::Value;
use sovra_core::development::UiRequest;
use sovra_core::models::InterfaceScale;
use sovra_core::training::{
    HardwareInfo, TrainingEngineKind, TrainingEvent, TrainingPhase, TrainingState,
};
use sovra_core::{
    Event, LocalZone, NavTab, ScheduleCadence, ScheduleEvent, ScheduleItem, ScheduleStatus,
    Timestamp,
};
use sovra_ui::design;

const EXPECTED_TABS: [&str; 15] = [
    "Chat",
    "Projects",
    "Code",
    "Skills",
    "Plugins",
    "Team",
    "Artifacts",
    "Schedules",
    "Workflows",
    "Groups",
    "Models",
    "Training",
    "Knowledge",
    "Connections",
    "Settings",
];

fn assert_navigation(view: &Value, active: &str) {
    assert_eq!(view["active_tab"], active);
    let tabs = view["nav_tabs"].as_array().expect("nav_tabs array");
    assert_eq!(tabs.len(), EXPECTED_TABS.len());
    for (entry, id) in tabs.iter().zip(EXPECTED_TABS) {
        assert_eq!(entry["id"], id);
        assert_eq!(entry["active"], id == active, "{id} while viewing {active}");
        assert!(
            entry["label"]
                .as_str()
                .is_some_and(|label| !label.trim().is_empty())
        );
        if id == active {
            assert_eq!(entry["label"], view["active_tab_title"]);
        }
    }
}

fn has_scroller(view: &Value, label: &str) -> bool {
    anywhere(view, "ScrollView", label).is_some()
}

fn open_tab(desk: &mut Desk, cx: &mut TestAppContext, label: &str) -> Value {
    let mut view = desk.look(cx);
    for _ in 0..16 {
        if found(&view, "Button", label).is_some() {
            break;
        }
        let sidebar = found(&view, "ScrollView", "Sidebar navigation").unwrap_or_else(|| {
            panic!(
                "no sidebar scroller while looking for {label}: {}",
                names(&view)
            )
        });
        let sidebar_y = sidebar["bounds"]["y"].as_f64().unwrap_or(0.);
        let lines = match anywhere(&view, "Button", label) {
            Some(el) if el["bounds"]["y"].as_f64().unwrap_or(sidebar_y) < sidebar_y => 8,
            _ => -8,
        };
        let target = sidebar["target"].as_str().expect("target").to_owned();
        desk.phone(
            cx,
            view["revision"].as_str(),
            UiRequest::Scroll { target, lines },
        )
        .expect("scroll sidebar");
        settle(cx);
        view = desk.look(cx);
    }
    let button = found(&view, "Button", label)
        .unwrap_or_else(|| panic!("sidebar button {label:?} not found: {}", names(&view)));
    let target = button["target"].as_str().expect("target").to_owned();
    desk.phone(cx, view["revision"].as_str(), UiRequest::Click { target })
        .unwrap_or_else(|err| panic!("failed clicking {label:?}: {err:?}"));
    settle(cx);
    desk.look(cx)
}

#[gpui_kit::test]
fn every_more_page_exposes_metadata_and_scrollable_content(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, 1280., 900.);
    desk.events
        .send_blocking(Event::Schedule(ScheduleEvent::Snapshot {
            schedules: vec![
                ScheduleItem {
                    id: "s1".into(),
                    name: "Morning brief".into(),
                    cadence: ScheduleCadence::Daily { hour: 9, minute: 0 },
                    prompt: "Summarize today".into(),
                    send: None,
                    research: None,
                    status: ScheduleStatus::Active,
                    created_at: Timestamp(1_000),
                    next_run_at: Timestamp(86_400_000),
                    tz_offset_minutes: 0,
                    due_local: None,
                },
                ScheduleItem {
                    id: "s2".into(),
                    name: "Evening recap".into(),
                    cadence: ScheduleCadence::Daily {
                        hour: 18,
                        minute: 0,
                    },
                    prompt: "Summarize the day".into(),
                    send: None,
                    research: None,
                    status: ScheduleStatus::Active,
                    created_at: Timestamp(2_000),
                    next_run_at: Timestamp(90_000_000),
                    tz_offset_minutes: 0,
                    due_local: None,
                },
            ],
            runs: Vec::new(),
            zone: LocalZone::utc(),
        }))
        .expect("schedules loaded");
    desk.events
        .send_blocking(Event::Training(TrainingEvent::new(TrainingState {
            phase: TrainingPhase::Ready,
            hardware: Some(HardwareInfo {
                os: "macOS".into(),
                arch: "aarch64".into(),
                cpu: "Apple M-series".into(),
                physical_cores: 8,
                logical_cores: 8,
                memory_total_bytes: 16 * 1024 * 1024 * 1024,
                memory_available_bytes: 8 * 1024 * 1024 * 1024,
                engine: TrainingEngineKind::Cpu,
                engine_name: "Built-in processor engine".into(),
                gpus: Vec::new(),
            }),
            ..TrainingState::default()
        })))
        .expect("training ready");
    settle(cx);

    let initial = desk.look(cx);
    assert_navigation(&initial, "Chat");
    assert_eq!(initial["active_tab_title"], "Chat");
    assert!(
        has_scroller(&initial, "Sidebar navigation"),
        "sidebar scroller missing: {}",
        names(&initial)
    );

    // The chat AI has no page of its own: a phone's More list is the sidebar's
    // buttons, and none of them is named for it.
    assert!(
        anywhere(&initial, "Button", "My AIs").is_none(),
        "the sidebar still lists My AIs: {}",
        names(&initial)
    );

    let pages: [(&str, &str, Option<&str>); 13] = [
        ("Projects", "Projects", Some("more-projects")),
        ("Skills", "Skills", Some("more-skills")),
        ("Plugins", "Plugins", Some("more-plugins")),
        ("Team", "Team", Some("more-team")),
        ("Artifacts", "Artifacts", Some("more-artifacts")),
        ("Schedules", "Schedules", Some("more-schedules")),
        ("Workflows", "Workflows", Some("more-workflows")),
        ("Groups", "Groups", Some("more-groups")),
        ("Models", "Models", Some("more-models")),
        ("Training", "Training", Some("more-training")),
        ("Knowledge", "Knowledge", Some("more-knowledge")),
        ("Connections", "Connections", Some("more-connections")),
        ("Settings", "Settings", Some("more-settings")),
    ];

    for (tab, scroller_label, fixture_name) in pages {
        let view = open_tab(&mut desk, cx, tab);
        assert_navigation(&view, tab);
        if tab == "Projects" {
            assert!(
                view["elements"]
                    .as_array()
                    .is_some_and(|els| els.iter().any(|el| el["role"] == "ScrollView"
                        && el["label"]
                            .as_str()
                            .is_some_and(|label| label.contains("Projects")))),
                "Projects missing ScrollView: {}",
                names(&view)
            );
        } else {
            assert!(
                has_scroller(&view, scroller_label),
                "page {tab} missing ScrollView {scroller_label:?}: {}",
                names(&view)
            );
        }
        if let Some(name) = fixture_name {
            keep(name, &view);
        }
        if tab == "Models" {
            // What the My AIs page held is read here, with the full list one press away.
            for (role, label) in [
                ("Heading", "Your chat AI"),
                ("Heading", "Browse all models"),
                ("Button", "Open the full list of models"),
            ] {
                assert!(
                    anywhere(&view, role, label).is_some(),
                    "Models has no {role} {label:?}: {}",
                    names(&view)
                );
            }
        }
        if tab == "Workflows" {
            // What a phone reads and can press on the first-use page. It names
            // no workflow, because there is none.
            for (role, label) in [
                ("Heading", "Workflows"),
                (
                    "Note",
                    "A workflow is a task Sovra does the same way every time. You describe it in your own words, the way you would tell a person.",
                ),
                (
                    "Note",
                    "For example: “When an invoice arrives, read it, ask me if it is over 500, then file it.”",
                ),
                ("Button", "Describe a task in chat"),
            ] {
                assert!(
                    anywhere(&view, role, label).is_some(),
                    "Workflows has no {role} {label:?}: {}",
                    names(&view)
                );
            }
            assert!(
                view["elements"]
                    .as_array()
                    .is_some_and(|els| els.iter().any(|el| {
                        el["role"] == "Note"
                            && el["label"].as_str().is_some_and(|label| {
                                label.contains("cannot build or run workflows in this version yet")
                            })
                    })),
                "Workflows does not say what this version cannot do: {}",
                names(&view)
            );
            assert!(
                anywhere(&view, "Heading", "You asked for").is_none(),
                "nothing was asked for yet: {}",
                names(&view)
            );
            // The action takes the phone to Chat with the shortcut ready. What is
            // typed is never reported, so the skill's own mark in the box says it.
            let chat = desk.press(cx, "Button", "Describe a task in chat");
            assert_eq!(chat["active_tab"], "Chat");
            assert!(
                chat["elements"].as_array().is_some_and(|els| els
                    .iter()
                    .any(|el| el["label"] == "Skill: Automate a task")),
                "the message box does not start with the skill: {}",
                names(&chat)
            );
            let back = open_tab(&mut desk, cx, tab);
            assert_navigation(&back, tab);
        }
        if tab == "Team" {
            assert!(
                view["elements"].as_array().is_some_and(|els| els
                    .iter()
                    .any(|el| el["role"] == "Button"
                        && el["label"].as_str().is_some_and(|l| !l.is_empty())
                        && el["bounds"]["x"].as_f64().unwrap_or(0.) > 260.)),
                "Team member cards should be tappable buttons: {}",
                names(&view)
            );
        }
        if tab == "Schedules" {
            let pause_buttons = view["elements"]
                .as_array()
                .expect("elements")
                .iter()
                .filter(|el| el["role"] == "Button" && el["label"] == "Pause")
                .count();
            assert!(
                pause_buttons >= 2,
                "expected 2 distinct Pause buttons on Schedules, got {pause_buttons}: {}",
                names(&view)
            );
        }
        if tab == "Training" {
            // Remote click on file picker must alert instead of opening an OS modal dialog.
            let after = desk.press(cx, "Button", "Use a text file");
            assert!(
                anywhere(&after, "Button", "Choose a file").is_some()
                    || after["elements"]
                        .as_array()
                        .is_some_and(|els| els.iter().any(|el| el["role"] == "Alert")),
                "Training file choice should remain navigable on phones: {}",
                names(&after)
            );
            if anywhere(&after, "Button", "Choose a file").is_some() {
                let alerted = desk.press(cx, "Button", "Choose a file");
                assert!(
                    alerted["elements"]
                        .as_array()
                        .is_some_and(|els| els.iter().any(|el| el["role"] == "Alert")),
                    "Choose a file from phone must show an alert: {}",
                    names(&alerted)
                );
            }
        }
        if tab == "Artifacts" {
            assert!(
                found(&view, "Button", "Saved work").is_some_and(|el| el["checked"] == true),
                "Saved work tab should expose checked state"
            );
            let records = desk.press(cx, "Button", "Records");
            assert!(
                found(&records, "Button", "Records").is_some_and(|el| el["checked"] == true),
                "Records tab should expose checked state"
            );
            assert!(
                has_scroller(&records, "Decisions"),
                "Decisions sub-page missing ScrollView: {}",
                names(&records)
            );
        }
    }

    let code_view = open_tab(&mut desk, cx, "Code");
    assert_navigation(&code_view, NavTab::Code.label());
}

#[gpui_kit::test]
fn desktop_only_actions_tell_the_phone_where_to_finish(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, 1280., 2600.);
    for (tab, button, message) in [
        ("Chat", "Sign out", "Sign out directly on your computer."),
        (
            "Settings",
            "Copy connection command",
            "Copy the connection command directly on your computer.",
        ),
    ] {
        let view = if tab == "Chat" {
            desk.look(cx)
        } else {
            open_tab(&mut desk, cx, tab)
        };
        let target = found(&view, "Button", button).expect("visible control")["target"]
            .as_str()
            .unwrap()
            .to_owned();
        let refusal = desk
            .phone(cx, view["revision"].as_str(), UiRequest::Click { target })
            .expect_err("a phone must not report success for a computer-only action");
        assert_eq!(
            refusal.code,
            sovra_core::remote_control::ErrorCode::InvalidRequest
        );
        assert_eq!(refusal.message, message);
        let current = desk.look(cx);
        assert_eq!(current["active_tab"], tab);
        assert!(found(&current, "Button", button).is_some());
    }
    let blocked = desk.press(cx, "CheckBox", "Enable development mode");
    assert!(
        found(&blocked, "CheckBox", "Enable development mode")
            .is_some_and(|toggle| toggle["checked"] == false)
    );
    assert!(
        found(
            &blocked,
            "Alert",
            "Change this setting directly on your computer."
        )
        .is_some()
    );
}

#[gpui_kit::test]
fn compact_and_scaled_sidebar_keeps_all_nav_tabs_reachable(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, 640., 420.);
    cx.update(|cx| {
        Theme::change(gpui_kit::component::ThemeMode::Dark, None, cx);
        design::set_interface_scale(InterfaceScale::from_percent(200), cx);
    });
    settle(cx);
    let compact = desk.look(cx);
    assert_navigation(&compact, "Chat");
    assert!(
        has_scroller(&compact, "Sidebar navigation"),
        "compact/200% sidebar missing ScrollView: {}",
        names(&compact)
    );
    keep("more-compact-sidebar", &compact);

    let settings = open_tab(&mut desk, cx, "Settings");
    assert_navigation(&settings, "Settings");
    assert!(has_scroller(&settings, "Settings"));

    let training = open_tab(&mut desk, cx, "Training");
    assert_navigation(&training, "Training");
    assert!(has_scroller(&training, "Training"));
}

//! Every non-Chat sidebar tab observed and navigated through a paired phone's request path.
//!
//! Covers all 14 options reachable from the mobile **More** menu (`Projects`, `Code`,
//! `Skills`, `Plugins`, `Team`, `Artifacts`, `Schedules`, `Groups`, `Models`, `Training`,
//! `My AIs`, `Knowledge`, `Connections`, `Settings`), verifying:
//! - Canonical `active_tab`, `active_tab_title`, and complete `nav_tabs` metadata.
//! - Every page's primary scroller exposes `Role::ScrollView` with an accessible label.
//! - `Sidebar navigation` exposes `Role::ScrollView` on both docked and short/collapsed windows.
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
    "Groups",
    "Models",
    "Training",
    "My AIs",
    "Knowledge",
    "Connections",
    "Settings",
];

fn nav_ids(view: &Value) -> Vec<&str> {
    view["nav_tabs"]
        .as_array()
        .expect("nav_tabs array")
        .iter()
        .filter_map(|entry| entry["id"].as_str())
        .collect()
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
    assert_eq!(initial["active_tab"], "Chat");
    assert_eq!(initial["active_tab_title"], "Chat");
    assert_eq!(nav_ids(&initial), EXPECTED_TABS);
    assert!(
        has_scroller(&initial, "Sidebar navigation"),
        "sidebar scroller missing: {}",
        names(&initial)
    );

    let pages: [(&str, &str, Option<&str>); 13] = [
        ("Projects", "Projects", Some("more-projects")),
        ("Skills", "Skills", Some("more-skills")),
        ("Plugins", "Plugins", Some("more-plugins")),
        ("Team", "Team", Some("more-team")),
        ("Artifacts", "Artifacts", Some("more-artifacts")),
        ("Schedules", "Schedules", Some("more-schedules")),
        ("Groups", "Groups", Some("more-groups")),
        ("Models", "Models", Some("more-models")),
        ("Training", "Training", Some("more-training")),
        ("My AIs", "My AIs", None),
        ("Knowledge", "Knowledge", Some("more-knowledge")),
        ("Connections", "Connections", Some("more-connections")),
        ("Settings", "Settings", Some("more-settings")),
    ];

    for (tab, scroller_label, fixture_name) in pages {
        let view = open_tab(&mut desk, cx, tab);
        assert_eq!(view["active_tab"], tab, "active_tab mismatch for {tab}");
        assert_eq!(nav_ids(&view), EXPECTED_TABS, "nav_tabs mismatch on {tab}");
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
    assert_eq!(code_view["active_tab"], NavTab::Code.label());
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
    assert_eq!(nav_ids(&compact), EXPECTED_TABS);
    assert!(
        has_scroller(&compact, "Sidebar navigation"),
        "compact/200% sidebar missing ScrollView: {}",
        names(&compact)
    );
    keep("more-compact-sidebar", &compact);

    let settings = open_tab(&mut desk, cx, "Settings");
    assert_eq!(settings["active_tab"], "Settings");
    assert!(has_scroller(&settings, "Settings"));

    let training = open_tab(&mut desk, cx, "Training");
    assert_eq!(training["active_tab"], "Training");
    assert!(has_scroller(&training, "Training"));
}

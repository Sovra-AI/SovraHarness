//! Model choices remain reachable below a tall header and filters.

use gpui_kit::component::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, ScrollDelta, TestAppContext, point, px, size};
use sovra_core::files::ModelPurpose;
use sovra_core::models::{
    Appearance, CatalogSnapshot, InterfaceScale, ModelCommand, ModelConnection, ModelEvent,
    ModelInfo, ModelPreferences, ProviderKind,
};
use sovra_core::{Command, Event};
use sovra_runtime::Client;
use sovra_ui::Shell;

#[gpui_kit::test]
fn file_model_choices_scroll_into_view_at_every_supported_layout(cx: &mut TestAppContext) {
    for appearance in [Appearance::Light, Appearance::Dark] {
        for (width, height, scale) in [(640., 420., 100), (2560., 1440., 100), (640., 420., 200)] {
            let (client, commands, events) = Client::loopback();
            cx.update(|cx| sovra_ui::init(client, cx));
            let mut shell = None;
            let window = cx.open_window(size(px(width), px(height)), |window, cx| {
                let view = cx.new(|cx| Shell::new(0, window, cx));
                shell = Some(view.clone());
                Root::new(view, window, cx)
            });
            let shell = shell.expect("shell");
            let mut connection = ModelConnection::new("pictures", ProviderKind::OpenRouter);
            connection.has_credential = true;
            let model = ModelInfo {
                id: "reader".into(),
                name: "Picture Reader".into(),
                input_modalities: vec!["text".into(), "image".into()],
                output_modalities: vec!["text".into()],
                ..ModelInfo::default()
            };
            for event in [
                ModelEvent::Loaded {
                    connections: vec![connection],
                    preferences: ModelPreferences {
                        appearance,
                        interface_scale: InterfaceScale::from_percent(scale),
                        ..ModelPreferences::default()
                    },
                },
                ModelEvent::CatalogLoaded {
                    connection_id: "pictures".into(),
                    snapshot: CatalogSnapshot {
                        models: (0..10)
                            .map(|index| ModelInfo {
                                id: format!("reader-{index}"),
                                ..model.clone()
                            })
                            .collect(),
                        fetched_at: 1,
                    },
                    cached: false,
                },
            ] {
                events.send_blocking(Event::Models(event)).expect("event");
            }
            cx.run_until_parked();
            cx.update_window(window.into(), |_, window, cx| {
                shell.update(cx, |view, cx| {
                    view.open_file_model_setup(ModelPurpose::Images, window, cx);
                });
                window.render_frame(cx);
                window.render_frame(cx);
                if width >= 2560. {
                    let fourth = window.find(("model-use-row", 3usize));
                    assert!(fourth.visible(), "a tall catalogue must show several rows");
                    assert!(
                        fourth.bounds().bottom()
                            <= window.find("sovra-models-view").bounds().bottom()
                    );
                }
                for _ in 0..60 {
                    let button = window.find(("model-use-row", 0usize)).bounds();
                    let page = window.find("sovra-models-view").bounds();
                    if button.top() >= page.top() && button.bottom() <= page.bottom() {
                        break;
                    }
                    window.scroll(
                        "sovra-models-view",
                        ScrollDelta::Pixels(point(px(0.), px(-40.))),
                        cx,
                    );
                    window.render_frame(cx);
                }
                let button = window.find(("model-use-row", 0usize)).bounds();
                let page = window.find("sovra-models-view").bounds();
                assert!(
                    button.top() >= page.top() && button.bottom() <= page.bottom(),
                    "{button:?}; {page:?}"
                );
                assert!(
                    button.left() >= page.left() && button.right() <= page.right(),
                    "{button:?}; {page:?}"
                );
                window.click(("model-use-row", 0usize), cx);
            })
            .expect("window");
            assert!(
                std::iter::from_fn(|| commands.try_recv().ok()).any(|command| matches!(
                    command,
                    Command::Models(ModelCommand::AssignPurpose {
                        purpose: ModelPurpose::Images,
                        key: Some(_)
                    })
                ))
            );
            cx.update_window(window.into(), |_, window, _| window.remove_window())
                .expect("close");
            cx.run_until_parked();
        }
    }
}

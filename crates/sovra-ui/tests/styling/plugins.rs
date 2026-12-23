//! Catalog controls use the native command boundary at narrow and enlarged sizes.
use super::*;
use sovra_core::{
    Command, Event,
    plugins::{
        InstalledPlugin, PluginCatalog, PluginCommand, PluginEntry, PluginEvent, PluginLibrary,
    },
};

#[gpui_kit::test]
fn workspace_samples_require_review_and_open_at_supported_sizes(cx: &mut TestAppContext) {
    use sovra_core::plugins::{WorkspaceCommand, WorkspaceEvent, WorkspaceExample};
    for (width, height, scale) in [
        (640., 420., 100),
        (2560., 1440., 100),
        (640., 420., 200),
        (2560., 1440., 200),
    ] {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let (client, commands, events) = Client::loopback();
            cx.update(|cx| {
                sovra_ui::init(client, cx);
                Theme::change(mode, None, cx);
                design::set_interface_scale(
                    sovra_core::models::InterfaceScale::from_percent(scale),
                    cx,
                );
            });
            let window = cx.open_window(size(px(width), px(height)), |window, cx| {
                let shell = cx.new(|cx| Shell::new(0, window, cx));
                shell.update(cx, |shell, cx| {
                    shell.select_tab(sovra_core::NavTab::Plugins, cx);
                });
                Root::new(shell, window, cx)
            });
            let example = WorkspaceExample::ProjectBoard;
            let (entry, bytes) = example.package().unwrap();
            let package = entry.verify_package(&bytes).unwrap();
            let mut library = PluginLibrary {
                catalog_url: None,
                installed: vec![InstalledPlugin {
                    entry: entry.clone(),
                    catalog_url: example.url().into(),
                    enabled: false,
                    github: None,
                }],
            };
            events
                .send_blocking(Event::Plugins(PluginEvent::Loaded(library.clone())))
                .unwrap();
            cx.executor()
                .advance_clock(std::time::Duration::from_millis(16));
            cx.run_until_parked();
            cx.update_window(window.into(), |_, window, cx| {
                reveal(window, ("plugin-workspace-example", 1usize), cx);
                window.click(("plugin-workspace-example", 1usize), cx);
            })
            .unwrap();
            assert!(std::iter::from_fn(|| commands.try_recv().ok()).any(|command| matches!(command, Command::Plugins(PluginCommand::Inspect { id }) if id == entry.id)));
            events
                .send_blocking(Event::Plugins(PluginEvent::Added {
                    id: entry.id.clone(),
                    package: package.clone(),
                    left_out: Vec::new(),
                    enabled: false,
                }))
                .unwrap();
            cx.executor()
                .advance_clock(std::time::Duration::from_millis(16));
            cx.run_until_parked();
            cx.update_window(window.into(), |_, window, cx| {
                window.render_frame(cx);
                let pending = window.find("plugin-workspace-next-step").bounds();
                let examples = window.find(("plugin-workspace-example", 1usize)).bounds();
                assert!(
                    pending.top() < examples.top(),
                    "approval comes before browsing more plugins"
                );
                reveal(window, ("plugin-code-cancel", 0usize), cx);
                window.click(("plugin-code-cancel", 0usize), cx);
                window.render_frame(cx);
                assert!(window.try_find("plugin-workspace-next-step").is_none());
                assert!(window.try_find(("plugin-code-allow", 0usize)).is_none());
            })
            .unwrap();
            assert!(
                !std::iter::from_fn(|| commands.try_recv().ok()).any(|command| matches!(
                    command,
                    Command::Plugins(PluginCommand::AllowCode { .. } | PluginCommand::Workspace(_))
                )),
                "cancel does not approve or open the plugin"
            );
            cx.update_window(window.into(), |_, window, cx| {
                reveal(window, ("plugin-workspace-example", 1usize), cx);
                window.click(("plugin-workspace-example", 1usize), cx);
            })
            .unwrap();
            events
                .send_blocking(Event::Plugins(PluginEvent::Details {
                    id: entry.id.clone(),
                    package: package.clone(),
                }))
                .unwrap();
            cx.executor()
                .advance_clock(std::time::Duration::from_millis(16));
            cx.run_until_parked();
            cx.update_window(window.into(), |_, window, cx| {
                reveal(window, ("plugin-code-allow", 0usize), cx);
                window.click(("plugin-code-allow", 0usize), cx);
            })
            .unwrap();
            assert!(std::iter::from_fn(|| commands.try_recv().ok()).any(|command| matches!(command, Command::Plugins(PluginCommand::AllowCode { id, package_sha256 }) if id == entry.id && package_sha256 == entry.sha256)));
            library.installed[0].enabled = true;
            events
                .send_blocking(Event::Plugins(PluginEvent::Loaded(library)))
                .unwrap();
            cx.executor()
                .advance_clock(std::time::Duration::from_millis(16));
            cx.run_until_parked();
            let request_id = std::iter::from_fn(|| commands.try_recv().ok())
                .find_map(|command| match command {
                    Command::Plugins(PluginCommand::Workspace(WorkspaceCommand::Open {
                        request_id,
                        ..
                    })) => Some(request_id),
                    _ => None,
                })
                .expect("approved example opens through the runtime");
            events
                .send_blocking(Event::Plugins(PluginEvent::Workspace(
                    WorkspaceEvent::Opened {
                        request_id,
                        session: 7,
                        plugin_id: entry.id.clone(),
                        package_sha256: entry.sha256,
                        workspace: std::sync::Arc::new(package.workspace.unwrap()),
                    },
                )))
                .unwrap();
            cx.executor()
                .advance_clock(std::time::Duration::from_millis(16));
            cx.run_until_parked();
            cx.update_window(window.into(), |_, window, cx| {
                window.render_frame(cx);
                for id in [
                    "plugin-workspace-back",
                    "plugin-workspace-sealed-box",
                    "plugin-workspace-reopen",
                ] {
                    let bounds = window.find(id).bounds();
                    assert!(
                        bounds.left() >= px(0.)
                            && bounds.right() <= px(width)
                            && bounds.top() >= px(0.)
                            && bounds.bottom() <= px(height),
                        "{id} leaves the window at {width}x{height} {scale}% {mode:?}: {bounds:?}"
                    );
                }
                // The page gets exactly the space below its toolbar, never the
                // controls above it and never past the window.
                let page = window.find("plugin-workspace-page").bounds();
                let toolbar = window.find("plugin-workspace-back").bounds();
                assert!(
                    page.top() >= toolbar.bottom() && page.bottom() <= px(height),
                    "the page leaves its pane at {scale}% {mode:?}: {page:?} below back {toolbar:?}, reopen {:?}, sealed box {:?}",
                    window.find("plugin-workspace-reopen").bounds(),
                    window.find("plugin-workspace-sealed-box").bounds(),
                );
                assert!(page.left() >= px(0.) && page.right() <= px(width));
                // Large text in a short window keeps the toolbar to one row, so the
                // plugin's page is not squeezed into a strip.
                let reopen = window.find("plugin-workspace-reopen").bounds();
                assert!(
                    (toolbar.center().y - reopen.center().y).abs() < px(1.),
                    "the toolbar wrapped at {scale}% {mode:?}: {toolbar:?} {reopen:?}"
                );
                // At 200% in the smallest window the reason it could not open needs the room.
                assert!(scale > 100 || page.size.height > px(0.));
                // The page is someone else's code: the toolbar says it is sealed in, with
                // the guide one click away.
                window.click("plugin-workspace-sealed-box", cx);
                // This display cannot show a page, so there is nothing to lose and
                // leaving must not ask. The question itself is tested in the crate.
                window.click("plugin-workspace-back", cx);
                window.render_frame(cx);
                assert!(window.try_find("plugin-workspace-confirm-exit").is_none());
                assert!(window.try_find("plugin-workspace-back").is_none());
                window.remove_window();
            })
            .unwrap();
            assert_eq!(
                cx.opened_url().as_deref(),
                Some(sovra_core::plugins::WORKSPACE_SAFETY_GUIDE),
                "Sealed box opens the workspace guide"
            );
        }
    }
}

/// Opens an installed Sovra plugin's full controls with **Manage** on its card.
/// Its controls then use ids numbered from 10 000 plus its place on the page.
fn manage(window: &mut gpui_kit::Window, official: usize, cx: &mut gpui_kit::App) -> usize {
    reveal(window, ("plugin-official-manage", official), cx);
    window.click(("plugin-official-manage", official), cx);
    window.render_frame(cx);
    10_000 + official
}

fn reveal(
    window: &mut gpui_kit::Window,
    id: impl Into<gpui_kit::ElementId>,
    cx: &mut gpui_kit::App,
) {
    reveal_in(window, "sovra-plugins-view", id, cx);
}

fn reveal_in(
    window: &mut gpui_kit::Window,
    pane_id: &'static str,
    id: impl Into<gpui_kit::ElementId>,
    cx: &mut gpui_kit::App,
) {
    let id = id.into();
    window.render_frame(cx);
    if pane_id == "sovra-plugins-view" && window.try_find(id.clone()).is_none() {
        // Like a person, open the other tab when the control is not on this one.
        for tab in ["plugin-tab-yours", "plugin-tab-official"] {
            if window.try_find(tab).is_some() {
                reveal_in(window, pane_id, tab, cx);
                window.click(tab, cx);
                window.render_frame(cx);
                if window.try_find(id.clone()).is_some() {
                    break;
                }
            }
        }
    }
    for _ in 0..60 {
        window.render_frame(cx);
        let pane = window.find(pane_id).bounds();
        let target = window.find(id.clone()).bounds();
        assert!(
            target.left() >= pane.left() && target.right() <= pane.right(),
            "plugin control overflows horizontally"
        );
        // Wrapped text at 200% in the smallest window can be taller than the pane;
        // a person reads it by scrolling, so its top in view is reachable.
        let taller_than_pane = target.size.height > pane.size.height;
        let visible = if taller_than_pane {
            target.top() >= pane.top() && target.top() < pane.bottom()
        } else {
            target.top() >= pane.top() && target.bottom() <= pane.bottom()
        };
        if visible {
            return;
        }
        let delta = if taller_than_pane || target.top() < pane.top() {
            pane.top() - target.top()
        } else {
            pane.bottom() - target.bottom()
        };
        window.scroll(
            pane_id,
            gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), delta)),
            cx,
        );
    }
    let pane = window.find(pane_id).bounds();
    let target = window.find(id).bounds();
    panic!("plugin control must be reachable: pane {pane:?}, control {target:?}");
}

#[gpui_kit::test]
fn catalog_download_and_activation_controls_fit_supported_sizes(cx: &mut TestAppContext) {
    for (width, height, scale) in [
        (640., 420., 100),
        (2560., 1440., 100),
        (640., 420., 200),
        (2560., 1440., 200),
    ] {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let (client, commands, events) = Client::loopback();
            cx.update(|cx| {
                sovra_ui::init(client, cx);
                Theme::change(mode, None, cx);
                design::set_interface_scale(
                    sovra_core::models::InterfaceScale::from_percent(scale),
                    cx,
                );
            });
            let window = cx.open_window(size(px(width), px(height)), |window, cx| {
                let shell = cx.new(|cx| Shell::new(0, window, cx));
                shell.update(cx, |shell, cx| {
                    shell.select_tab(sovra_core::NavTab::Plugins, cx);
                });
                Root::new(shell, window, cx)
            });
            cx.update_window(window.into(), |_, window, cx| {
                reveal(window, "plugin-catalog-url", cx);
                window.click("plugin-catalog-url", cx);
                window.input("https://example.github.io/plugins/catalog.json", cx);
                reveal(window, "plugin-browse", cx);
                window.click("plugin-browse", cx);
            })
            .unwrap();
            assert!(std::iter::from_fn(|| commands.try_recv().ok()).any(|command| matches!(command, Command::Plugins(PluginCommand::Browse { url }) if url == "https://example.github.io/plugins/catalog.json")));
            let entry = PluginEntry::for_package(
                "https://example.github.io/plugins/package.json".into(),
                include_bytes!("../../../../examples/plugins/packages/weekly-planning-1.0.0.json"),
            )
            .unwrap();
            events
                .send_blocking(Event::Plugins(PluginEvent::Catalog {
                    url: "https://example.github.io/plugins/catalog.json".into(),
                    catalog: PluginCatalog {
                        schema_version: 1,
                        plugins: vec![entry.clone()],
                        next: Some("https://example.github.io/plugins/page2.json".into()),
                        previous: None,
                    },
                }))
                .unwrap();
            cx.executor()
                .advance_clock(std::time::Duration::from_millis(16));
            cx.run_until_parked();
            cx.update_window(window.into(), |_, window, cx| {
                reveal(window, ("plugin-install", 0usize), cx);
                window.click(("plugin-install", 0usize), cx);
            })
            .unwrap();
            assert!(std::iter::from_fn(|| commands.try_recv().ok()).any(|command| matches!(command, Command::Plugins(PluginCommand::Install { id }) if id == entry.id)));
            events
                .send_blocking(Event::Plugins(PluginEvent::Loaded(PluginLibrary {
                    catalog_url: Some("https://example.github.io/plugins/catalog.json".into()),
                    installed: vec![InstalledPlugin {
                        entry: entry.clone(),
                        catalog_url: "https://example.github.io/plugins/catalog.json".into(),
                        enabled: false,
                        github: None,
                    }],
                })))
                .unwrap();
            cx.executor()
                .advance_clock(std::time::Duration::from_millis(16));
            cx.run_until_parked();
            cx.update_window(window.into(), |_, window, cx| {
                reveal(window, ("plugin-toggle", 0usize), cx);
                window.click(("plugin-toggle", 0usize), cx);
            })
            .unwrap();
            assert!(std::iter::from_fn(|| commands.try_recv().ok()).any(|command| matches!(command, Command::Plugins(PluginCommand::SetEnabled { id, enabled: true }) if id == entry.id)));
            cx.update_window(window.into(), |_, window, _| window.remove_window())
                .unwrap();
        }
    }
}

#[gpui_kit::test]
fn plugin_services_use_the_existing_connection_form_without_auto_connecting(
    cx: &mut TestAppContext,
) {
    use sovra_core::plugins::{PluginPackage, PluginService};
    let (client, commands, events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let window = cx.open_window(size(px(1280.), px(820.)), |window, cx| {
        let shell = cx.new(|cx| Shell::new(0, window, cx));
        shell.update(cx, |shell, cx| {
            shell.select_tab(sovra_core::NavTab::Plugins, cx);
        });
        Root::new(shell, window, cx)
    });
    let mut package: PluginPackage = serde_json::from_slice(include_bytes!(
        "../../../../examples/plugins/packages/weekly-planning-1.0.0.json"
    ))
    .unwrap();
    package.services.push(PluginService {
        name: "Planning service".into(),
        address: "https://planning.example/mcp".into(),
    });
    let entry = PluginEntry::for_package(
        "https://example.com/package.json".into(),
        &serde_json::to_vec(&package).unwrap(),
    )
    .unwrap();
    for enabled in [false, true] {
        events
            .send_blocking(Event::Plugins(PluginEvent::Loaded(PluginLibrary {
                catalog_url: None,
                installed: vec![InstalledPlugin {
                    entry: entry.clone(),
                    catalog_url: "https://example.com/catalog.json".into(),
                    enabled,
                    github: None,
                }],
            })))
            .unwrap();
        events
            .send_blocking(Event::Plugins(PluginEvent::Details {
                id: entry.id.clone(),
                package: package.clone(),
            }))
            .unwrap();
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(16));
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| {
            reveal(window, ("plugin-service", 0usize), cx);
            if enabled {
                assert_ne!(
                    window.find(("plugin-service", 0usize)).disabled(),
                    Some(true)
                );
            } else {
                assert_eq!(
                    window.find(("plugin-service", 0usize)).disabled(),
                    Some(true)
                );
            }
            if enabled {
                window.click(("plugin-service", 0usize), cx);
            }
        })
        .unwrap();
    }
    assert!(
        !std::iter::from_fn(|| commands.try_recv().ok()).any(|command| matches!(
            command,
            Command::Mcp(sovra_core::mcp::McpCommand::Connect { .. })
        ))
    );
    cx.update_window(window.into(), |_, window, cx| {
        reveal_in(window, "connections-scroll", "mcp-connect", cx);
        assert_ne!(window.find("mcp-connect").disabled(), Some(true));
        window.click("mcp-connect", cx);
    })
    .unwrap();
    assert!(std::iter::from_fn(|| commands.try_recv().ok()).any(|command| matches!(command, Command::Mcp(sovra_core::mcp::McpCommand::Connect { name, address, secret: None }) if name == "Planning service" && address == "https://planning.example/mcp")));
}

fn github_plugin() -> InstalledPlugin {
    let snapshot = sovra_core::plugins::RepositorySnapshot {
        repository: sovra_core::plugins::GitHubRepository::parse("owner/writing-skills")
            .expect("valid repository"),
        commit: "0123456789abcdef0123456789abcdef01234567".into(),
        description: Some("Helpers for writing letters and notes.".into()),
        skills: vec![
            sovra_core::plugins::repository_skill(
                "letters".into(),
                "letters",
                "Write a kind letter.",
                "Ask who the letter is for.".into(),
            )
            .expect("valid skill"),
        ],
        manifests: Vec::new(),
        module: None,
        workspace_assets: std::collections::BTreeMap::default(),
        left_out: Vec::new(),
    };
    let (entry, _, pin) = snapshot.package().expect("package");
    InstalledPlugin {
        entry,
        catalog_url: snapshot.repository.web_url(),
        enabled: true,
        github: Some(pin),
    }
}

#[gpui_kit::test]
fn github_add_check_and_update_controls_fit_supported_sizes(cx: &mut TestAppContext) {
    for (width, height, scale) in [
        (640., 420., 100),
        (2560., 1440., 100),
        (640., 420., 200),
        (2560., 1440., 200),
    ] {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let (client, commands, events) = Client::loopback();
            cx.update(|cx| {
                sovra_ui::init(client, cx);
                Theme::change(mode, None, cx);
                design::set_interface_scale(
                    sovra_core::models::InterfaceScale::from_percent(scale),
                    cx,
                );
            });
            let window = cx.open_window(size(px(width), px(height)), |window, cx| {
                let shell = cx.new(|cx| Shell::new(0, window, cx));
                shell.update(cx, |shell, cx| {
                    shell.select_tab(sovra_core::NavTab::Plugins, cx);
                });
                Root::new(shell, window, cx)
            });
            cx.update_window(window.into(), |_, window, cx| {
                reveal(window, "plugin-github-address", cx);
                window.click("plugin-github-address", cx);
                window.input("https://github.com/owner/writing-skills", cx);
                reveal(window, "plugin-github-add", cx);
                let address = window.find("plugin-github-address").bounds();
                let add = window.find("plugin-github-add").bounds();
                assert!(
                    add.size.width <= address.size.width,
                    "Add from GitHub is wider than its address field"
                );
                window.click("plugin-github-add", cx);
                reveal(window, "plugin-catalog-url", cx);
                reveal(window, "plugin-browse", cx);
                let catalog = window.find("plugin-catalog-url").bounds();
                let load = window.find("plugin-browse").bounds();
                assert!(
                    load.size.width <= catalog.size.width,
                    "Load catalog is wider than its address field"
                );
            })
            .unwrap();
            assert!(std::iter::from_fn(|| commands.try_recv().ok()).any(|command| matches!(command, Command::Plugins(PluginCommand::AddFromGitHub { address }) if address == "https://github.com/owner/writing-skills")));
            let plugin = github_plugin();
            let id = plugin.entry.id.clone();
            events
                .send_blocking(Event::Plugins(PluginEvent::Loaded(PluginLibrary {
                    catalog_url: None,
                    installed: vec![plugin],
                })))
                .unwrap();
            cx.executor()
                .advance_clock(std::time::Duration::from_millis(16));
            cx.run_until_parked();
            cx.update_window(window.into(), |_, window, cx| {
                reveal(window, ("plugin-check-update", 0usize), cx);
                window.click(("plugin-check-update", 0usize), cx);
            })
            .unwrap();
            assert!(std::iter::from_fn(|| commands.try_recv().ok()).any(|command| matches!(&command, Command::Plugins(PluginCommand::CheckForUpdate { id: checked }) if *checked == id)));
            events
                .send_blocking(Event::Plugins(PluginEvent::UpdateReady {
                    id: id.clone(),
                    changes: sovra_core::plugins::PluginChanges {
                        added: vec![
                            "A much longer skill title that has to wrap on a narrow window".into(),
                        ],
                        changed: vec!["letters".into()],
                        dependencies_changed: true,
                        ..Default::default()
                    },
                }))
                .unwrap();
            cx.executor()
                .advance_clock(std::time::Duration::from_millis(16));
            cx.run_until_parked();
            cx.update_window(window.into(), |_, window, cx| {
                // The review can be taller than a small window; its button must still be reachable
                // and nothing in it may overflow sideways.
                window.render_frame(cx);
                let note = window
                    .find("plugin-update-dependencies")
                    .label()
                    .unwrap_or_default()
                    .to_owned();
                assert!(note.contains("Its required plugins have changed"), "{note}");
                reveal(window, "plugin-apply-update", cx);
                window.click("plugin-apply-update", cx);
            })
            .unwrap();
            assert!(std::iter::from_fn(|| commands.try_recv().ok()).any(|command| matches!(&command, Command::Plugins(PluginCommand::ApplyUpdate { id: applied }) if *applied == id)));
        }
    }
}

#[gpui_kit::test]
fn removing_a_plugin_asks_twice_and_fits_supported_sizes(cx: &mut TestAppContext) {
    for (width, height, scale) in [
        (640., 420., 100),
        (2560., 1440., 100),
        (640., 420., 200),
        (2560., 1440., 200),
    ] {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let (client, commands, events) = Client::loopback();
            cx.update(|cx| {
                sovra_ui::init(client, cx);
                Theme::change(mode, None, cx);
                design::set_interface_scale(
                    sovra_core::models::InterfaceScale::from_percent(scale),
                    cx,
                );
            });
            let window = cx.open_window(size(px(width), px(height)), |window, cx| {
                let shell = cx.new(|cx| Shell::new(0, window, cx));
                shell.update(cx, |shell, cx| {
                    shell.select_tab(sovra_core::NavTab::Plugins, cx);
                });
                Root::new(shell, window, cx)
            });
            let plugin = github_plugin();
            let id = plugin.entry.id.clone();
            events
                .send_blocking(Event::Plugins(PluginEvent::Loaded(PluginLibrary {
                    catalog_url: None,
                    installed: vec![plugin],
                })))
                .unwrap();
            cx.executor()
                .advance_clock(std::time::Duration::from_millis(16));
            cx.run_until_parked();
            while commands.try_recv().is_ok() {}
            cx.update_window(window.into(), |_, window, cx| {
                assert!(window.try_find(("plugin-remove-warning", 0usize)).is_none());
                reveal(window, ("plugin-remove", 0usize), cx);
                window.click(("plugin-remove", 0usize), cx);
                window.render_frame(cx);
                reveal(window, ("plugin-remove-warning", 0usize), cx);
            })
            .unwrap();
            assert!(
                matches!(commands.try_recv(), Ok(Command::Plugins(PluginCommand::Inspect { id: inspected })) if inspected == id)
            );
            assert!(
                commands.try_recv().is_err(),
                "review never changes the installation"
            );
            // Even a damaged or missing package must still be removable.
            events
                .send_blocking(Event::Plugins(PluginEvent::Error(
                    "Cannot read package".into(),
                )))
                .unwrap();
            cx.executor()
                .advance_clock(std::time::Duration::from_millis(16));
            cx.run_until_parked();
            cx.update_window(window.into(), |_, window, cx| {
                reveal(window, ("plugin-cleanup-chat", 0usize), cx);
                reveal(window, ("plugin-remove", 0usize), cx);
                window.click(("plugin-remove", 0usize), cx);
            })
            .unwrap();
            assert!(std::iter::from_fn(|| commands.try_recv().ok()).any(|command| matches!(&command, Command::Plugins(PluginCommand::Remove { id: removed }) if *removed == id)));
            events
                .send_blocking(Event::Plugins(
                    PluginEvent::Loaded(PluginLibrary::default()),
                ))
                .unwrap();
            events
                .send_blocking(Event::Plugins(PluginEvent::Removed {
                    id: id.clone(),
                    title: "owner/writing-skills".into(),
                }))
                .unwrap();
            cx.executor()
                .advance_clock(std::time::Duration::from_millis(16));
            cx.run_until_parked();
            cx.update_window(window.into(), |_, window, cx| {
                window.render_frame(cx);
                assert!(window.try_find(("plugin-remove", 0usize)).is_none());
                assert!(window.try_find(("plugin-remove-warning", 0usize)).is_none());
                reveal(window, "plugin-notice", cx);
                window.remove_window();
            })
            .unwrap();
        }
    }
}

fn plugins_window(
    cx: &mut TestAppContext,
    (width, height, scale): (f32, f32, u16),
    mode: ThemeMode,
) -> (
    gpui_kit::WindowHandle<Root>,
    async_channel::Receiver<Command>,
    async_channel::Sender<Event>,
) {
    let (client, commands, events) = Client::loopback();
    cx.update(|cx| {
        sovra_ui::init(client, cx);
        Theme::change(mode, None, cx);
        design::set_interface_scale(sovra_core::models::InterfaceScale::from_percent(scale), cx);
    });
    let window = cx.open_window(size(px(width), px(height)), |window, cx| {
        let shell = cx.new(|cx| Shell::new(0, window, cx));
        shell.update(cx, |shell, cx| {
            shell.select_tab(sovra_core::NavTab::Plugins, cx);
        });
        Root::new(shell, window, cx)
    });
    (window, commands, events)
}

/// The computer pool: the official plugin without boards, and its place on the page.
fn pool() -> (usize, &'static sovra_core::plugins::OfficialPlugin) {
    sovra_core::plugins::OFFICIAL_PLUGINS
        .iter()
        .enumerate()
        .find(|(_, plugin)| plugin.boards.is_empty())
        .expect("the computer pool")
}

const SIZES: [(f32, f32, u16); 4] = [
    (640., 420., 100),
    (2560., 1440., 100),
    (640., 420., 200),
    (2560., 1440., 200),
];

#[gpui_kit::test]
fn switched_off_plugin_shows_its_own_offline_cleanup_guide_and_connections(
    cx: &mut TestAppContext,
) {
    let (window, commands, events) = plugins_window(cx, SIZES[0], ThemeMode::Dark);
    let (plugin, mut package) = official_plugin(false);
    let id = plugin.entry.id.clone();
    package.skills[0].name = "uninstall-plugin".into();
    package.skills[0].instructions = "Stop the test worker on each computer.".into();
    package.services.push(sovra_core::plugins::PluginService {
        name: "Worker dashboard".into(),
        address: "https://example.com/mcp".into(),
    });
    events
        .send_blocking(Event::Plugins(PluginEvent::Loaded(PluginLibrary {
            installed: vec![plugin],
            catalog_url: None,
        })))
        .unwrap();
    cx.run_until_parked();
    let (pool, _) = pool();
    let managed = 10_000 + pool;
    cx.update_window(window.into(), |_, window, cx| {
        manage(window, pool, cx);
        reveal(window, ("plugin-remove", managed), cx);
        window.click(("plugin-remove", managed), cx);
    })
    .unwrap();
    events
        .send_blocking(Event::Plugins(PluginEvent::Details { id, package }))
        .unwrap();
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        reveal(window, ("plugin-cleanup-copy", managed), cx);
        window.click(("plugin-cleanup-copy", managed), cx);
        let copied = cx.read_from_clipboard().unwrap().text().unwrap();
        assert!(copied.contains("Stop the test worker on each computer."));
        assert!(copied.contains("Worker dashboard (https://example.com/mcp)"));
        reveal(window, ("plugin-cleanup-chat", managed), cx);
        window.click(("plugin-cleanup-chat", managed), cx);
        window.render_frame(cx);
        assert!(window.try_find("sovra-plugins-view").is_none());
        window.remove_window();
    })
    .unwrap();
    assert!(
        !std::iter::from_fn(|| commands.try_recv().ok()).any(|cmd| matches!(
            cmd,
            Command::Plugins(PluginCommand::SetEnabled { .. } | PluginCommand::Remove { .. })
        ))
    );
}

#[gpui_kit::test]
fn a_first_visit_offers_the_example_plugin_at_supported_sizes(cx: &mut TestAppContext) {
    for sizing in SIZES {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let (window, commands, _events) = plugins_window(cx, sizing, mode);
            cx.update_window(window.into(), |_, window, cx| {
                reveal(window, "plugin-add-example", cx);
                window.click("plugin-add-example", cx);
                reveal(window, "plugin-template-link", cx);
            })
            .unwrap();
            assert!(std::iter::from_fn(|| commands.try_recv().ok()).any(|command| matches!(&command, Command::Plugins(PluginCommand::AddFromGitHub { address }) if address == sovra_core::plugins::PLUGIN_TEMPLATE)));
            cx.update_window(window.into(), |_, window, _| window.remove_window())
                .unwrap();
        }
    }
}

#[gpui_kit::test]
fn the_sealed_box_is_explained_up_front_with_its_guide_one_click_away(cx: &mut TestAppContext) {
    for sizing in SIZES {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let (window, commands, _events) = plugins_window(cx, sizing, mode);
            cx.update_window(window.into(), |_, window, cx| {
                reveal(window, "plugins-safety", cx);
                let note = window.find("plugins-safety").bounds();
                let search = window.find("plugin-search").bounds();
                assert!(
                    note.top() >= search.top(),
                    "the promise sits in the page's welcome band, under the search"
                );
                let text = window.find("plugins-safety-text").bounds();
                assert!(
                    text.size.width * 2. >= note.size.width,
                    "the sentence keeps most of the note's width instead of a sliver beside the button"
                );
                reveal(window, "plugin-safety-guide", cx);
                window.click("plugin-safety-guide", cx);
                window.remove_window();
            })
            .unwrap();
            assert_eq!(
                cx.opened_url().as_deref(),
                Some(sovra_core::plugins::PLUGIN_SAFETY_GUIDE),
                "the button opens the sealed-box guide in the browser"
            );
            assert!(
                !std::iter::from_fn(|| commands.try_recv().ok()).any(|command| matches!(
                    command,
                    Command::Plugins(
                        PluginCommand::SetEnabled { .. }
                            | PluginCommand::AllowCode { .. }
                            | PluginCommand::AddFromGitHub { .. }
                            | PluginCommand::Remove { .. }
                    )
                )),
                "reading about safety changes nothing"
            );
        }
    }
}

#[gpui_kit::test]
fn whats_included_opens_inside_its_plugin_card_and_closes_without_a_command(
    cx: &mut TestAppContext,
) {
    use sovra_core::plugins::{PluginPackage, PluginService};
    for sizing in SIZES {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let (window, commands, events) = plugins_window(cx, sizing, mode);
            let plugin = github_plugin();
            let id = plugin.entry.id.clone();
            let mut package: PluginPackage = serde_json::from_slice(include_bytes!(
                "../../../../examples/plugins/packages/weekly-planning-1.0.0.json"
            ))
            .unwrap();
            package.services.push(PluginService {
                name: "A planning service with a long name that has to wrap".into(),
                address: "https://planning.example/a/very/long/address/for/the/mcp/server".into(),
            });
            events
                .send_blocking(Event::Plugins(PluginEvent::Loaded(PluginLibrary {
                    catalog_url: None,
                    installed: vec![plugin],
                })))
                .unwrap();
            cx.executor()
                .advance_clock(std::time::Duration::from_millis(16));
            cx.run_until_parked();
            cx.update_window(window.into(), |_, window, cx| {
                assert!(window.try_find("plugin-empty").is_none());
                reveal(window, ("plugin-details", 0usize), cx);
                window.click(("plugin-details", 0usize), cx);
            })
            .unwrap();
            assert!(std::iter::from_fn(|| commands.try_recv().ok()).any(|command| matches!(&command, Command::Plugins(PluginCommand::Inspect { id: inspected }) if *inspected == id)));
            events
                .send_blocking(Event::Plugins(PluginEvent::Details {
                    id: id.clone(),
                    package,
                }))
                .unwrap();
            cx.executor()
                .advance_clock(std::time::Duration::from_millis(16));
            cx.run_until_parked();
            cx.update_window(window.into(), |_, window, cx| {
                reveal(window, ("plugin-service", 0usize), cx);
                let card = window.find(("plugin-card", 0usize)).bounds();
                let included = window.find(("plugin-included", 0usize)).bounds();
                assert!(
                    included.top() >= card.top() && included.bottom() <= card.bottom(),
                    "what's included belongs to its plugin's card"
                );
                reveal(window, ("plugin-details", 0usize), cx);
                window.click(("plugin-details", 0usize), cx);
                window.render_frame(cx);
                assert!(window.try_find(("plugin-included", 0usize)).is_none());
            })
            .unwrap();
            assert!(
                commands.try_recv().is_err(),
                "hiding the details asks the runtime for nothing"
            );
            cx.update_window(window.into(), |_, window, _| window.remove_window())
                .unwrap();
        }
    }
}

#[gpui_kit::test]
fn the_ways_to_add_sit_side_by_side_only_when_they_fit(cx: &mut TestAppContext) {
    for sizing in SIZES {
        let (window, _commands, _events) = plugins_window(cx, sizing, ThemeMode::Light);
        cx.update_window(window.into(), |_, window, cx| {
            // The first frame measures the column; the second lays out for it.
            window.render_frame(cx);
            reveal(window, "plugin-github-add", cx);
            let github = window.find("plugin-add-github").bounds();
            let folder = window.find("plugin-add-folder").bounds();
            let wide = sizing.0 > 2000.;
            if wide {
                assert!(
                    folder.left() > github.right(),
                    "wide windows put the folder beside GitHub"
                );
            } else {
                assert!(
                    folder.left() <= github.left(),
                    "narrow windows stack the ways"
                );
            }
            window.remove_window();
        })
        .unwrap();
    }
}

/// This repository's date helper as Sovra would add it from GitHub.
fn code_plugin() -> (InstalledPlugin, sovra_core::plugins::PluginPackage) {
    use sovra_core::plugins::{GitHubRepository, RepositorySnapshot};
    let snapshot = RepositorySnapshot {
        repository: GitHubRepository::parse("Sovra-AI/SovraHarness")
            .expect("the date helper is a valid plugin"),
        commit: "0123456789abcdef0123456789abcdef01234567".into(),
        description: None,
        skills: Vec::new(),
        manifests: vec![(
            sovra_core::plugins::CODE_MANIFEST_PATH.into(),
            include_bytes!("../../../../sovra-plugin.json").to_vec(),
        )],
        module: Some(include_bytes!("../../../../plugin.wasm").to_vec()),
        workspace_assets: std::collections::BTreeMap::default(),
        left_out: Vec::new(),
    };
    let (entry, bytes, pin) = snapshot
        .package()
        .expect("the date helper is a valid plugin");
    let package = entry
        .verify_package(&bytes)
        .expect("the date helper is a valid plugin");
    (
        InstalledPlugin {
            entry,
            catalog_url: snapshot.repository.web_url(),
            enabled: false,
            github: Some(pin),
        },
        package,
    )
}

#[gpui_kit::test]
fn a_code_plugin_turns_on_only_after_its_access_is_shown_and_allowed(cx: &mut TestAppContext) {
    let (plugin, package) = code_plugin();
    for (width, height, scale) in [
        (640., 420., 100),
        (2560., 1440., 100),
        (640., 420., 200),
        (2560., 1440., 200),
    ] {
        let (client, commands, events) = Client::loopback();
        cx.update(|cx| {
            sovra_ui::init(client, cx);
            design::set_interface_scale(
                sovra_core::models::InterfaceScale::from_percent(scale),
                cx,
            );
        });
        let window = cx.open_window(size(px(width), px(height)), |window, cx| {
            let shell = cx.new(|cx| Shell::new(0, window, cx));
            shell.update(cx, |shell, cx| {
                shell.select_tab(sovra_core::NavTab::Plugins, cx);
            });
            Root::new(shell, window, cx)
        });
        let settle = |cx: &mut TestAppContext| {
            cx.executor()
                .advance_clock(std::time::Duration::from_millis(16));
            cx.run_until_parked();
        };
        events
            .send_blocking(Event::Plugins(PluginEvent::Loaded(PluginLibrary {
                catalog_url: None,
                installed: vec![plugin.clone()],
            })))
            .unwrap();
        settle(cx);
        cx.update_window(window.into(), |_, window, cx| {
            reveal(window, ("plugin-toggle", 0usize), cx);
            window.click(("plugin-toggle", 0usize), cx);
        })
        .unwrap();
        let sent: Vec<_> = std::iter::from_fn(|| commands.try_recv().ok()).collect();
        assert!(
            sent.iter().any(|command| matches!(command, Command::Plugins(PluginCommand::Inspect { id }) if *id == plugin.entry.id)),
            "Turn on first shows what the code can reach: {sent:?}"
        );
        assert!(
            !sent.iter().any(|command| matches!(
                command,
                Command::Plugins(PluginCommand::SetEnabled { .. })
            )),
            "a code plugin is never switched on by the first press"
        );

        // Until the details arrive, there is nothing to allow.
        cx.update_window(window.into(), |_, window, cx| {
            reveal(window, ("plugin-code-allow", 0usize), cx);
            window.click(("plugin-code-allow", 0usize), cx);
        })
        .unwrap();
        assert!(commands.try_recv().is_err(), "Allow waits for the details");

        let mut detailed = package.clone();
        detailed.dependencies = Some(sovra_core::plugins::DependencyManifest {
            schema_version: 1,
            version: "1.0.0".into(),
            dependencies: vec![sovra_core::plugins::PluginDependency {
                name: "dates".into(),
                repository: sovra_core::plugins::GitHubRepository {
                    owner: "Sovra-AI".into(),
                    name: "sovra-dates".into(),
                },
                version: "1.2.3".into(),
                commit: "0123456789abcdef0123456789abcdef01234567".into(),
                network: Vec::new(),
                tools: vec!["count_days".into()],
            }],
        });
        events
            .send_blocking(Event::Plugins(PluginEvent::Details {
                id: plugin.entry.id.clone(),
                package: detailed,
            }))
            .unwrap();
        settle(cx);
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            let question = window
                .find(("plugin-code-approval", 0usize))
                .label()
                .unwrap_or_default()
                .to_owned();
            assert!(question.starts_with("Allow Sovra-AI/SovraHarness to run its own code?"));
            assert!(question.contains("cannot use the internet"), "{question}");
            assert!(
                question.contains("Count the days between two dates"),
                "{question}"
            );
            assert!(
                question.contains("Includes required plugin: sovra-dates 1.2.3"),
                "{question}"
            );
            let included = window
                .find(("plugin-required-plugin", 0usize))
                .label()
                .unwrap_or_default()
                .to_owned();
            assert!(included.contains("Included automatically"), "{included}");
            assert!(included.contains("sovra-dates 1.2.3"), "{included}");
            reveal(window, ("plugin-code-allow", 0usize), cx);
            window.click(("plugin-code-allow", 0usize), cx);
        })
        .unwrap();
        assert!(std::iter::from_fn(|| commands.try_recv().ok()).any(|command| matches!(command, Command::Plugins(PluginCommand::AllowCode { id, package_sha256 }) if *id == plugin.entry.id && *package_sha256 == plugin.entry.sha256)));
        cx.update_window(window.into(), |_, window, _| window.remove_window())
            .unwrap();
    }
}

/// The official plugin as it is once installed, with its starter skill.
fn official_plugin(enabled: bool) -> (InstalledPlugin, sovra_core::plugins::PluginPackage) {
    let (_, official) = pool();
    let snapshot = sovra_core::plugins::RepositorySnapshot {
        repository: official.github(),
        commit: "0123456789abcdef0123456789abcdef01234567".into(),
        description: Some(official.summary.into()),
        skills: vec![
            sovra_core::plugins::repository_skill(
                official.starter().skill.into(),
                official.starter().skill,
                "Start a pool of computers.",
                "Ask which computer should lead the pool.".into(),
            )
            .expect("valid skill"),
        ],
        manifests: Vec::new(),
        module: None,
        workspace_assets: std::collections::BTreeMap::default(),
        left_out: Vec::new(),
    };
    let (entry, bytes, pin) = snapshot.package().expect("package");
    let package = entry.verify_package(&bytes).expect("verified package");
    let plugin = InstalledPlugin {
        entry,
        catalog_url: snapshot.repository.web_url(),
        enabled,
        github: Some(pin),
    };
    (plugin, package)
}

#[gpui_kit::test]
fn a_catalog_plugin_with_the_same_id_stays_under_your_plugins(cx: &mut TestAppContext) {
    let (index, _) = pool();
    let (client, _commands, events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let window = cx.open_window(size(px(1280.), px(900.)), |window, cx| {
        let view = cx.new(|cx| Shell::new(0, window, cx));
        view.update(cx, |shell, cx| {
            shell.select_tab(sovra_core::NavTab::Plugins, cx);
        });
        Root::new(view, window, cx)
    });
    let (mut item, _) = official_plugin(true);
    item.github = None;
    item.catalog_url = "https://example.org/catalog.json".into();
    events
        .send_blocking(Event::Plugins(PluginEvent::Loaded(PluginLibrary {
            catalog_url: None,
            installed: vec![item],
        })))
        .unwrap();
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(16));
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_filter_count(window, "plugin-tab-yours", 1);
        assert!(window.try_find(("plugin-official-try", index)).is_none());
        assert!(window.try_find(("plugin-official-manage", index)).is_none());
        assert!(accessible(window, ("plugin-official-card", index)).contains("Check Your plugins"));
    })
    .unwrap();
}

#[gpui_kit::test]
fn an_official_plugin_installs_with_one_click_then_offers_to_try_it(cx: &mut TestAppContext) {
    let (pool, official) = pool();
    for sizing in SIZES {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let (client, commands, events) = Client::loopback();
            cx.update(|cx| {
                sovra_ui::init(client, cx);
                Theme::change(mode, None, cx);
                design::set_interface_scale(
                    sovra_core::models::InterfaceScale::from_percent(sizing.2),
                    cx,
                );
            });
            let mut shell = None;
            let window = cx.open_window(size(px(sizing.0), px(sizing.1)), |window, cx| {
                let view = cx.new(|cx| Shell::new(0, window, cx));
                view.update(cx, |shell, cx| {
                    shell.select_tab(sovra_core::NavTab::Plugins, cx);
                });
                shell = Some(view.clone());
                Root::new(view, window, cx)
            });
            let shell = shell.expect("shell view");
            while commands.try_recv().is_ok() {}
            cx.update_window(window.into(), |_, window, cx| {
                // What it does is on the page before anything is installed.
                window.render_frame(cx);
                assert!(window.try_find(("plugin-official-card", pool)).is_some());
                // Before it is on, the card says what it does, to help you decide.
                assert!(window.try_find(("plugin-official-about", pool)).is_some());
                assert!(window.try_find(("plugin-official-try", pool)).is_none());
                assert!(
                    window
                        .try_find(("plugin-official-action", pool * 8 + 1))
                        .is_none(),
                    "next steps appear once it is on"
                );
                reveal(window, ("plugin-official-install", pool), cx);
                window.click(("plugin-official-install", pool), cx);
            })
            .unwrap();
            let sent: Vec<_> = std::iter::from_fn(|| commands.try_recv().ok()).collect();
            assert!(
                matches!(sent.as_slice(), [Command::Plugins(PluginCommand::InstallOfficial { id })] if *id == official.id()),
                "one click sends exactly one install: {sent:?}"
            );

            let (plugin, package) = official_plugin(true);
            events
                .send_blocking(Event::Plugins(PluginEvent::Loaded(PluginLibrary {
                    catalog_url: None,
                    installed: vec![plugin],
                })))
                .unwrap();
            events
                .send_blocking(Event::Skills(sovra_core::skills::SkillEvent::Loaded {
                    skills: package.skills(true),
                    issues: Vec::new(),
                }))
                .unwrap();
            events
                .send_blocking(Event::Plugins(PluginEvent::Added {
                    id: official.id(),
                    package,
                    left_out: Vec::new(),
                    enabled: true,
                }))
                .unwrap();
            cx.executor()
                .advance_clock(std::time::Duration::from_millis(16));
            cx.run_until_parked();
            cx.update_window(window.into(), |_, window, cx| {
                assert!(window.try_find(("plugin-official-install", pool)).is_none());
                reveal(window, "plugin-notice", cx);
                // What it does, what it needs, and what it is not stay on the card.
                assert!(window.try_find(("plugin-official-about", pool)).is_some());
                let card = window.find(("plugin-official-card", pool)).bounds();
                let summary = window.find(("plugin-official-summary", pool)).bounds();
                let action = window.find(("plugin-official-try", pool)).bounds();
                assert!(
                    action.top() + px(1.) >= summary.bottom()
                        && action.bottom() <= card.bottom() + px(1.)
                        && action.left() >= card.left() - px(1.)
                        && action.right() <= card.right() + px(1.),
                    "the next step stays inside the card, below the summary"
                );
                // Its full controls are one Manage away, under its everyday name.
                let managed = manage(window, pool, cx);
                let name = accessible(window, ("plugin-card", managed));
                assert!(name.contains(official.title), "{name}");
                reveal(window, ("plugin-official-back", pool), cx);
                window.click(("plugin-official-back", pool), cx);
                window.render_frame(cx);
                for step in 1..official.actions.len() {
                    // Every next step stays reachable, wrapping at narrow sizes.
                    reveal(window, ("plugin-official-action", pool * 8 + step), cx);
                }
                reveal(window, ("plugin-official-try", pool), cx);
                window.click(("plugin-official-try", pool), cx);
                assert_eq!(
                    shell.read(cx).workspace().active_tab,
                    sovra_core::NavTab::Chat,
                    "Try it in chat opens the chat with its starter request"
                );
                window.remove_window();
            })
            .unwrap();
        }
    }
}

/// The official plugin that works through a local Docker service (Supabase), and its
/// place on the page.
fn with_connection() -> (usize, &'static sovra_core::plugins::OfficialPlugin) {
    sovra_core::plugins::OFFICIAL_PLUGINS
        .iter()
        .enumerate()
        .find(|(_, plugin)| plugin.connection.is_some())
        .expect("an official plugin with a connection")
}

/// An official plugin as it is once installed, with its starter skill only.
fn installed_official(
    index: usize,
    enabled: bool,
) -> (InstalledPlugin, sovra_core::plugins::PluginPackage) {
    let official = &sovra_core::plugins::OFFICIAL_PLUGINS[index];
    let snapshot = sovra_core::plugins::RepositorySnapshot {
        repository: official.github(),
        commit: "0123456789abcdef0123456789abcdef01234567".into(),
        description: Some(official.summary.into()),
        skills: vec![
            sovra_core::plugins::repository_skill(
                official.starter().skill.into(),
                official.starter().skill,
                "Connect the account.",
                "Check the tools, then guide the sign-in.".into(),
            )
            .expect("valid skill"),
        ],
        manifests: Vec::new(),
        module: None,
        workspace_assets: std::collections::BTreeMap::default(),
        left_out: Vec::new(),
    };
    let (entry, bytes, pin) = snapshot.package().expect("package");
    let package = entry.verify_package(&bytes).expect("verified package");
    let plugin = InstalledPlugin {
        entry,
        catalog_url: snapshot.repository.web_url(),
        enabled,
        github: Some(pin),
    };
    (plugin, package)
}

#[gpui_kit::test]
fn an_official_plugin_with_a_service_offers_connect_first_then_says_connected(
    cx: &mut TestAppContext,
) {
    use sovra_core::mcp::{McpEvent, McpPhase, McpService};

    let (index, official) = with_connection();
    let connection = official.connection.expect("a connection");
    for sizing in SIZES {
        let (client, commands, events) = Client::loopback();
        cx.update(|cx| {
            sovra_ui::init(client, cx);
            Theme::change(ThemeMode::Light, None, cx);
            design::set_interface_scale(
                sovra_core::models::InterfaceScale::from_percent(sizing.2),
                cx,
            );
        });
        let mut shell = None;
        let window = cx.open_window(size(px(sizing.0), px(sizing.1)), |window, cx| {
            let view = cx.new(|cx| Shell::new(0, window, cx));
            view.update(cx, |shell, cx| {
                shell.select_tab(sovra_core::NavTab::Plugins, cx);
            });
            shell = Some(view.clone());
            Root::new(view, window, cx)
        });
        let shell = shell.expect("shell view");
        while commands.try_recv().is_ok() {}
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            // Nothing to connect before it is installed and on.
            assert!(window.try_find(("plugin-official-card", index)).is_some());
            assert!(
                window
                    .try_find(("plugin-official-connect", index))
                    .is_none()
            );
        })
        .unwrap();

        cx.update_window(window.into(), |_, window, cx| {
            reveal(window, ("plugin-official-install", index), cx);
            window.click(("plugin-official-install", index), cx);
        })
        .unwrap();
        assert!(std::iter::from_fn(|| commands.try_recv().ok()).any(|command|
            matches!(command, Command::Plugins(PluginCommand::InstallOfficial { id }) if id == official.id())));

        let (plugin, package) = installed_official(index, true);
        events
            .send_blocking(Event::Plugins(PluginEvent::Loaded(PluginLibrary {
                catalog_url: None,
                installed: vec![plugin],
            })))
            .unwrap();
        events
            .send_blocking(Event::Skills(sovra_core::skills::SkillEvent::Loaded {
                skills: package.skills(true),
                issues: Vec::new(),
            }))
            .unwrap();
        events
            .send_blocking(Event::Plugins(PluginEvent::Added {
                id: official.id(),
                package,
                left_out: Vec::new(),
                enabled: true,
            }))
            .unwrap();
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(16));
        cx.run_until_parked();
        assert!(std::iter::from_fn(|| commands.try_recv().ok()).any(|command|
            matches!(command, Command::Mcp(sovra_core::mcp::McpCommand::Connect { name, address, secret: None })
                if name == connection.name && address == connection.address)),
            "The initial click connects after installation without another form");
        cx.update_window(window.into(), |_, window, cx| {
            // Once on, connecting the account is the first step, before the next steps.
            reveal(window, ("plugin-official-connect", index), cx);
            assert!(window.try_find(("plugin-official-try", index)).is_some());
            window.click(("plugin-official-connect", index), cx);
            assert_eq!(
                shell.read(cx).workspace().active_tab,
                sovra_core::NavTab::Plugins,
                "Starting a local service stays on its plugin card"
            );
        })
        .unwrap();
        assert!(
            std::iter::from_fn(|| commands.try_recv().ok()).any(|command| matches!(
                command,
                Command::Mcp(sovra_core::mcp::McpCommand::Connect { name, address, secret: None })
                    if name == connection.name && address == connection.address
            )),
            "Connect sends the service's name and address, with no secret"
        );

        // A saved Connected phase is not a fresh check. Until the host and the
        // service have both answered, the card does not say Connected.
        events
            .send_blocking(Event::Mcp(McpEvent::Upsert(McpService {
                id: "supabase".into(),
                name: connection.name.into(),
                address: connection.address.into(),
                phase: McpPhase::Connected,
                message: String::new(),
                tools: Vec::new(),
                ..McpService::default()
            })))
            .unwrap();
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(16));
        cx.run_until_parked();
        shell.update(cx, |shell, cx| {
            shell.select_tab(sovra_core::NavTab::Plugins, cx);
        });
        cx.update_window(window.into(), |_, window, cx| {
            reveal(window, ("plugin-official-host", index), cx);
            let words = window
                .find(("plugin-official-host", index))
                .label()
                .unwrap_or("")
                .to_owned();
            assert!(
                !words.contains("Connected"),
                "saved phase alone must not say connected: {words}"
            );
            assert!(
                window
                    .try_find(("plugin-official-connect", index))
                    .is_none()
            );
        })
        .unwrap();
        events
            .send_blocking(Event::Mcp(McpEvent::LocalService(
                sovra_core::plugins::LocalServiceReport {
                    address: connection.address.into(),
                    host: sovra_core::plugins::HostProbe::Running,
                    service: sovra_core::plugins::ServiceProbe::Answering,
                },
            )))
            .unwrap();
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(16));
        cx.run_until_parked();
        shell.update(cx, |shell, cx| {
            shell.select_tab(sovra_core::NavTab::Plugins, cx);
        });
        cx.update_window(window.into(), |_, window, cx| {
            reveal(window, ("plugin-official-connect", index), cx);
            window.click(("plugin-official-connect", index), cx);
            assert_eq!(
                shell.read(cx).workspace().active_tab,
                sovra_core::NavTab::Plugins,
                "a connected service's button is settled, not a way to Connections"
            );
            // The starter skill is now the primary next step and still works.
            reveal(window, ("plugin-official-try", index), cx);
            window.click(("plugin-official-try", index), cx);
            assert_eq!(
                shell.read(cx).workspace().active_tab,
                sovra_core::NavTab::Plugins
            );
            window.remove_window();
        })
        .unwrap();
    }
}

#[gpui_kit::test]
fn a_saved_supabase_connection_waits_for_docker_and_the_service(cx: &mut TestAppContext) {
    use sovra_core::mcp::{McpEvent, McpPhase, McpService};
    use sovra_core::plugins::{HostProbe, LocalServiceReport, ServiceProbe};

    let (index, official) = with_connection();
    let connection = official.connection.expect("a connection");
    let (client, commands, events) = Client::loopback();
    cx.update(|cx| {
        sovra_ui::init(client, cx);
        Theme::change(ThemeMode::Light, None, cx);
        design::set_interface_scale(sovra_core::models::InterfaceScale::from_percent(100), cx);
    });
    let mut shell = None;
    let window = cx.open_window(size(px(640.), px(420.)), |window, cx| {
        let view = cx.new(|cx| Shell::new(0, window, cx));
        view.update(cx, |shell, cx| {
            shell.select_tab(sovra_core::NavTab::Plugins, cx);
        });
        shell = Some(view.clone());
        Root::new(view, window, cx)
    });
    let shell = shell.expect("shell view");
    let (plugin, package) = installed_official(index, true);
    events
        .send_blocking(Event::Plugins(PluginEvent::Loaded(PluginLibrary {
            catalog_url: None,
            installed: vec![plugin],
        })))
        .unwrap();
    events
        .send_blocking(Event::Skills(sovra_core::skills::SkillEvent::Loaded {
            skills: package.skills(true),
            issues: Vec::new(),
        }))
        .unwrap();
    events
        .send_blocking(Event::Mcp(McpEvent::Upsert(McpService {
            id: "supabase".into(),
            name: connection.name.into(),
            address: connection.address.into(),
            phase: McpPhase::Connected,
            message: String::new(),
            tools: Vec::new(),
            ..McpService::default()
        })))
        .unwrap();

    let report = |host, service| {
        Event::Mcp(McpEvent::LocalService(LocalServiceReport {
            address: connection.address.into(),
            host,
            service,
        }))
    };
    let show = |cx: &mut TestAppContext,
                shell: &gpui_kit::Entity<Shell>,
                events: &async_channel::Sender<Event>,
                event: Event| {
        events.send_blocking(event).unwrap();
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(16));
        cx.run_until_parked();
        shell.update(cx, |shell, cx| {
            shell.select_tab(sovra_core::NavTab::Plugins, cx);
        });
    };
    let host_words = |window: &mut gpui_kit::Window, cx: &mut gpui_kit::App| {
        reveal(window, ("plugin-official-host", index), cx);
        window
            .find(("plugin-official-host", index))
            .label()
            .unwrap_or("")
            .to_owned()
    };

    // Installed and stopped, and Sovra can start it: no extra choice, not Connected.
    show(
        cx,
        &shell,
        &events,
        report(HostProbe::Stopped { can_start: true }, ServiceProbe::Silent),
    );
    cx.update_window(window.into(), |_, window, cx| {
        let words = host_words(window, cx);
        assert!(words.contains("Docker"), "{words}");
        assert!(words.contains("has to start"), "{words}");
        assert!(!words.to_ascii_lowercase().contains("connected"), "{words}");
        assert!(
            window
                .try_find(("plugin-official-connect", index))
                .is_none()
        );
        assert!(
            window
                .try_find(("plugin-official-host-action", index))
                .is_none()
        );
    })
    .unwrap();

    // Host up, service silent: still not Connected.
    show(
        cx,
        &shell,
        &events,
        report(HostProbe::Running, ServiceProbe::Silent),
    );
    cx.update_window(window.into(), |_, window, cx| {
        let words = host_words(window, cx);
        assert!(words.contains("not answering"), "{words}");
        assert!(
            window
                .try_find(("plugin-official-connect", index))
                .is_none()
        );
    })
    .unwrap();

    // Both checks passed: Connected, and only then.
    show(
        cx,
        &shell,
        &events,
        report(HostProbe::Running, ServiceProbe::Answering),
    );
    cx.update_window(window.into(), |_, window, cx| {
        reveal(window, ("plugin-official-connect", index), cx);
        let label = window
            .find(("plugin-official-connect", index))
            .label()
            .unwrap_or("")
            .to_owned();
        assert!(
            label.to_ascii_lowercase().contains("connected"),
            "ready only after both checks: {label}"
        );
        assert!(
            window
                .try_find(("plugin-official-host-action", index))
                .is_none()
        );
    })
    .unwrap();

    // The computer needs the person to open Docker: one Start Docker action.
    show(
        cx,
        &shell,
        &events,
        report(
            HostProbe::Stopped { can_start: false },
            ServiceProbe::Silent,
        ),
    );
    while commands.try_recv().is_ok() {}
    cx.update_window(window.into(), |_, window, cx| {
        let words = host_words(window, cx);
        assert!(!words.to_ascii_lowercase().contains("connected"), "{words}");
        reveal(window, ("plugin-official-host-action", index), cx);
        assert_eq!(
            window.find(("plugin-official-host-action", index)).label(),
            Some("Start Docker")
        );
        assert!(
            window
                .try_find(("plugin-official-connect", index))
                .is_none()
        );
        window.click(("plugin-official-host-action", index), cx);
    })
    .unwrap();
    assert!(
        std::iter::from_fn(|| commands.try_recv().ok()).any(|command| matches!(
            command,
            Command::Mcp(sovra_core::mcp::McpCommand::StartLocalHost { address })
                if address == connection.address
        )),
        "Start Docker starts the installed host without another question"
    );
    show(
        cx,
        &shell,
        &events,
        report(HostProbe::Running, ServiceProbe::Answering),
    );
    cx.update_window(window.into(), |_, window, cx| {
        reveal(window, ("plugin-official-connect", index), cx);
        assert!(
            window
                .find(("plugin-official-connect", index))
                .label()
                .unwrap_or("")
                .to_ascii_lowercase()
                .contains("connected")
        );
    })
    .unwrap();

    // Not installed: one Install Docker action, which opens the setup skill.
    show(
        cx,
        &shell,
        &events,
        report(HostProbe::Missing, ServiceProbe::Silent),
    );
    cx.update_window(window.into(), |_, window, cx| {
        reveal(window, ("plugin-official-host-action", index), cx);
        assert_eq!(
            window.find(("plugin-official-host-action", index)).label(),
            Some("Install Docker")
        );
        assert!(
            window
                .try_find(("plugin-official-connect", index))
                .is_none()
        );
        window.click(("plugin-official-host-action", index), cx);
        assert_eq!(
            shell.read(cx).workspace().active_tab,
            sovra_core::NavTab::Chat,
            "Install Docker opens the setup skill, which asks before it installs"
        );
        window.remove_window();
    })
    .unwrap();
}

/// An official board plugin as it is once installed and on.
fn installed_board_plugin(index: usize) -> InstalledPlugin {
    let official = &sovra_core::plugins::OFFICIAL_PLUGINS[index];
    let snapshot = sovra_core::plugins::RepositorySnapshot {
        repository: official.github(),
        commit: "0123456789abcdef0123456789abcdef01234567".into(),
        description: Some(official.summary.into()),
        skills: vec![
            sovra_core::plugins::repository_skill(
                official.starter().skill.into(),
                official.starter().skill,
                "Set up the board.",
                "Help me set up my board.".into(),
            )
            .expect("valid skill"),
        ],
        manifests: Vec::new(),
        module: None,
        workspace_assets: std::collections::BTreeMap::default(),
        left_out: Vec::new(),
    };
    let (entry, _, pin) = snapshot.package().expect("package");
    InstalledPlugin {
        entry,
        catalog_url: snapshot.repository.web_url(),
        enabled: true,
        github: Some(pin),
    }
}

#[gpui_kit::test]
fn a_board_is_set_up_with_its_key_before_start_developing_opens_code(cx: &mut TestAppContext) {
    use sovra_core::code::{CodeCommand, CodeEvent, board_access::BoardAccess};

    let index = sovra_core::plugins::OFFICIAL_PLUGINS
        .iter()
        .position(|plugin| plugin.boards.contains(&"raspberry-pi"))
        .expect("the Raspberry Pi plugin");
    let address = "pi@raspberrypi.local";
    for sizing in SIZES {
        let (window, commands, events) = plugins_window(cx, sizing, ThemeMode::Dark);
        events
            .send_blocking(Event::Plugins(PluginEvent::Loaded(PluginLibrary {
                catalog_url: None,
                installed: vec![installed_board_plugin(index)],
            })))
            .unwrap();
        cx.run_until_parked();
        while commands.try_recv().is_ok() {}
        cx.update_window(window.into(), |_, window, cx| {
            let set_up = format!("plugin-official-code-{index}-0");
            reveal(window, set_up.clone(), cx);
            window.click(set_up, cx);
            reveal(window, "plugin-board-guide", cx);
            // Which Pi it is stays optional, for the exact model's pins.
            reveal(window, "plugin-board-model", cx);
            reveal(window, "plugin-board-address", cx);
            // Start developing waits for the key: a click sends nothing.
            reveal(window, "plugin-board-start", cx);
            window.click("plugin-board-start", cx);
            assert!(window.try_find("plugin-board-password").is_none());
            reveal(window, "plugin-board-check", cx);
        })
        .unwrap();
        let sent: Vec<_> = std::iter::from_fn(|| commands.try_recv().ok()).collect();
        assert!(
            matches!(sent.as_slice(), [Command::Code(CodeCommand::CheckBoardAccess { address: sent })] if sent == address),
            "opening the panel looks for the board at its usual address, and only that: {sent:?}"
        );

        // A board that never answered doesn't ask for its password.
        events
            .send_blocking(Event::Code(CodeEvent::BoardAccess {
                address: address.into(),
                access: BoardAccess::Failed("Couldn't reach the board.".into()),
            }))
            .unwrap();
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| {
            reveal(window, "plugin-board-status", cx);
            assert!(window.try_find("plugin-board-password").is_none());
        })
        .unwrap();

        events
            .send_blocking(Event::Code(CodeEvent::BoardAccess {
                address: address.into(),
                access: BoardAccess::NeedsKey {
                    public_key: "ssh-ed25519 AAAA me@laptop".into(),
                },
            }))
            .unwrap();
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| {
            reveal(window, "plugin-board-password", cx);
            window.click("plugin-board-password", cx);
            window.input("temppwd", cx);
            reveal(window, "plugin-board-add-key", cx);
            window.click("plugin-board-add-key", cx);
        })
        .unwrap();
        let sent: Vec<_> = std::iter::from_fn(|| commands.try_recv().ok()).collect();
        assert!(
            matches!(sent.as_slice(), [Command::Code(CodeCommand::AddBoardKey { address: sent, password })] if sent == address && password.0 == "temppwd"),
            "the password goes once, in the command"
        );

        events
            .send_blocking(Event::Code(CodeEvent::BoardAccess {
                address: address.into(),
                access: BoardAccess::Ready,
            }))
            .unwrap();
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| {
            reveal(window, "plugin-board-start", cx);
            window.click("plugin-board-start", cx);
        })
        .unwrap();
        cx.run_until_parked();
        let sent: Vec<_> = std::iter::from_fn(|| commands.try_recv().ok()).collect();
        assert!(
            sent.iter().any(|command| matches!(command, Command::Code(CodeCommand::NewBoardProject { model, address: Some(sent), exact: None }) if model == "raspberry-pi" && sent == address)),
            "Start developing opens a project for that board, with \"Not sure\" sending no exact model: {sent:?}"
        );
        cx.update_window(window.into(), |_, window, _| window.remove_window())
            .unwrap();
    }
}

#[gpui_kit::test]
fn choosing_a_board_installs_its_plugin_and_opens_the_setup(cx: &mut TestAppContext) {
    use sovra_core::code::CodeCommand;

    let index = sovra_core::plugins::OFFICIAL_PLUGINS
        .iter()
        .position(|plugin| plugin.boards.contains(&"beaglebone-black"))
        .expect("the BeagleBone plugin");
    let official = &sovra_core::plugins::OFFICIAL_PLUGINS[index];
    for sizing in SIZES {
        let (window, commands, events) = plugins_window(cx, sizing, ThemeMode::Light);
        cx.run_until_parked();
        while commands.try_recv().is_ok() {}
        cx.update_window(window.into(), |_, window, cx| {
            // Not installed: the board question is the only thing to do, no Install step.
            assert!(
                window
                    .try_find(("plugin-official-install", index))
                    .is_none()
            );
            let board = format!("plugin-official-code-{index}-0");
            reveal(window, board.clone(), cx);
            window.click(board, cx);
        })
        .unwrap();
        let sent: Vec<_> = std::iter::from_fn(|| commands.try_recv().ok()).collect();
        assert!(
            matches!(sent.as_slice(), [
                Command::Plugins(PluginCommand::InstallOfficial { id }),
                Command::Code(CodeCommand::CheckBoardAccess { address }),
            ] if *id == official.id() && address == "debian@beaglebone.local"),
            "one click installs and starts looking for the board: {sent:?}"
        );
        events
            .send_blocking(Event::Plugins(PluginEvent::Loaded(PluginLibrary {
                catalog_url: None,
                installed: vec![installed_board_plugin(index)],
            })))
            .unwrap();
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| {
            reveal(window, "plugin-board-guide", cx);
            reveal(window, "plugin-board-start", cx);
            // Only a Raspberry Pi or Pico asks which model it is.
            assert!(window.try_find("plugin-board-model").is_none());
            // Its full controls say who made it, never a commit ID.
            let managed = manage(window, index, cx);
            let label = window
                .find(("plugin-card", managed))
                .label()
                .unwrap_or_default()
                .to_string();
            assert!(
                label.contains("Made by Sovra") && !label.contains("version"),
                "{label}"
            );
            // Its own "set up" chat shortcut is not offered beside the board choice.
            let set_up = official
                .actions
                .iter()
                .position(|action| action.skill.starts_with("set-up-"))
                .expect("a set-up shortcut");
            assert!(
                window
                    .try_find(("plugin-official-action", index * 8 + set_up))
                    .is_none()
            );
            window.remove_window();
        })
        .unwrap();
    }
}

fn accessible(window: &gpui_kit::Window, id: impl Into<gpui_kit::ElementId>) -> String {
    window.find(id).label().unwrap_or_default().to_string()
}

/// Filter chips put the count in the accessible name (`Made by Sovra, 8 plugins`).
fn assert_filter_count(window: &gpui_kit::Window, id: &str, count: usize) {
    let label = accessible(window, id.to_string());
    let shown = label
        .split(|c: char| !c.is_ascii_digit())
        .any(|part| part == count.to_string());
    assert!(shown, "{id} should show {count}: {label}");
}

fn card_inside_column(
    window: &gpui_kit::Window,
    cx: &gpui_kit::App,
    card: impl Into<gpui_kit::ElementId>,
    summary: impl Into<gpui_kit::ElementId>,
    action: impl Into<gpui_kit::ElementId>,
) {
    let column = window.find("plugin-browser").bounds();
    let card = window.find(card).bounds();
    let summary = window.find(summary).bounds();
    let action = window.find(action).bounds();
    assert!(
        card.left() >= column.left() - px(1.) && card.right() <= column.right() + px(1.),
        "plugin card overflows its column: {card:?} in {column:?}"
    );
    let minimum = design::tokens(cx)
        .layout
        .card_min_width
        .to_pixels(window.rem_size())
        .min(column.size.width);
    assert!(
        card.size.width + px(1.) >= minimum,
        "plugin card squeezed: {card:?} minimum {minimum:?}"
    );
    assert!(
        action.top() + px(1.) >= summary.bottom()
            && action.bottom() <= card.bottom() + px(1.)
            && action.left() >= card.left() - px(1.)
            && action.right() <= card.right() + px(1.),
        "primary action must sit inside the card, below the summary: {action:?} {summary:?} {card:?}"
    );
}

#[gpui_kit::test]
fn plugins_page_reads_as_the_same_catalogue_as_skills(cx: &mut TestAppContext) {
    for (width, height, scale) in [
        (640., 420., 100),
        (2560., 1440., 100),
        (640., 420., 200),
        (2560., 1440., 200),
    ] {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let (window, _commands, events) = plugins_window(cx, (width, height, scale), mode);
            let mut on = github_plugin();
            on.entry.id = "test.letters".into();
            on.entry.title = "Letter helper".into();
            on.entry.description = "Helps you write a letter.".into();
            on.enabled = true;
            let mut off = github_plugin();
            off.entry.id = "test.notes".into();
            off.entry.title = "Note helper".into();
            off.entry.description = "Helps you keep a note.".into();
            off.enabled = false;
            let entry = PluginEntry::for_package(
                "https://example.github.io/plugins/package.json".into(),
                include_bytes!("../../../../examples/plugins/packages/weekly-planning-1.0.0.json"),
            )
            .unwrap();
            events
                .send_blocking(Event::Plugins(PluginEvent::Loaded(PluginLibrary {
                    catalog_url: None,
                    installed: vec![on, off],
                })))
                .unwrap();
            events
                .send_blocking(Event::Plugins(PluginEvent::Catalog {
                    url: "https://example.github.io/plugins/catalog.json".into(),
                    catalog: PluginCatalog {
                        schema_version: 1,
                        plugins: vec![entry.clone()],
                        next: None,
                        previous: None,
                    },
                }))
                .unwrap();
            cx.executor()
                .advance_clock(std::time::Duration::from_millis(16));
            cx.run_until_parked();
            cx.update_window(window.into(), |_, window, cx| {
                window.render_frame(cx);
                window.render_frame(cx);
                let hero = accessible(window, "plugins-hero");
                assert!(
                    hero.contains("Plugins") && hero.to_lowercase().contains("plugin"),
                    "welcome band: {hero}"
                );
                assert!(window.try_find("plugin-search").is_some());
                for (index, plugin) in sovra_core::plugins::OFFICIAL_PLUGINS.iter().enumerate() {
                    let name = accessible(window, ("plugin-official-card", index));
                    assert!(
                        name.contains(plugin.title) && name.contains(plugin.summary),
                        "{name}"
                    );
                    let about = accessible(window, ("plugin-official-about", index));
                    assert!(
                        plugin.does.iter().all(|line| about.contains(line))
                            && about.contains(plugin.needs)
                            && about.contains(plugin.good_to_know),
                        "{about}"
                    );
                    let action: gpui_kit::ElementId = if plugin.boards.is_empty() {
                        let label = if plugin
                            .connection
                            .is_some_and(|connection| connection.host.is_some())
                        {
                            "Start on this computer"
                        } else {
                            "Install"
                        };
                        assert!(
                            accessible(window, ("plugin-official-install", index))
                                .contains(label),
                            "a new plugin offers its initial action: {label}"
                        );
                        ("plugin-official-install", index).into()
                    } else {
                        assert!(window
                            .try_find(("plugin-official-install", index))
                            .is_none());
                        format!("plugin-official-code-{index}-0").into()
                    };
                    card_inside_column(
                        window,
                        cx,
                        ("plugin-official-card", index),
                        ("plugin-official-summary", index),
                        action,
                    );
                }
                card_inside_column(
                    window,
                    cx,
                    ("plugin-workspace-card", 0usize),
                    ("plugin-workspace-summary", 0usize),
                    ("plugin-workspace-example", 0usize),
                );
                let column = window.find("plugin-browser").bounds();
                let wide = column.size.width
                    >= design::tokens(cx)
                        .layout
                        .content_min_width
                        .to_pixels(window.rem_size())
                        * 1.6;
                let official: Vec<_> = (0..sovra_core::plugins::OFFICIAL_PLUGINS.len())
                    .map(|index| window.find(("plugin-official-card", index)).bounds())
                    .collect();
                let side_by_side = official.iter().any(|a| {
                    official
                        .iter()
                        .any(|b| (a.top() - b.top()).abs() < px(1.) && a.left() < b.left())
                });
                assert_eq!(
                    side_by_side, wide,
                    "wide plugin columns show cards side by side; narrow ones stack them ({width}x{height} @{scale}% {mode:?})"
                );
                let (pool_index, plugin) = pool();
                let sampled = accessible(window, ("plugin-official-card", pool_index));
                assert!(
                    sampled.contains(plugin.title)
                        && sampled.contains(plugin.summary)
                        && sampled.contains("Not added")
                        && !sampled.contains(plugin.repository),
                    "{sampled}"
                );
                assert!(
                    accessible(window, ("plugin-official-install", pool_index)).contains("Install"),
                    "the main action is Install"
                );
                let first = window.find(("plugin-official-card", 0usize)).bounds();
                let second = window.find(("plugin-official-card", 1usize)).bounds();
                if width <= 640. {
                    assert!(
                        second.top() + px(1.) >= first.bottom(),
                        "at 640 the second Sovra plugin starts below the first: {first:?} {second:?}"
                    );
                } else if width >= 2560. {
                    assert!(
                        (first.top() - second.top()).abs() < px(1.) && second.left() > first.left(),
                        "a wide window puts two Sovra plugins on one row: {first:?} {second:?}"
                    );
                }
                // Two tabs: Made by Sovra (open first) and Your plugins.
                // Chrome and Voice each have a built-in card outside the catalog.
                let official = sovra_core::plugins::OFFICIAL_PLUGINS.len() + 2;
                let samples = sovra_core::plugins::WorkspaceExample::ALL.len();
                assert_filter_count(window, "plugin-tab-official", official + samples);
                assert_filter_count(window, "plugin-tab-yours", 2 + 1);
                assert!(window.try_find("voice-plugin").is_some());
                assert!(window.try_find(("plugin-workspace-card", 0usize)).is_some());
                assert!(window.try_find(("plugin-card", 0usize)).is_none());
                assert!(window.try_find("plugin-add-github").is_none());
                assert!(window.try_find(("plugin-catalog-entry", 0usize)).is_none());
                reveal(window, "plugin-tab-yours", cx);
                window.click("plugin-tab-yours", cx);
                window.render_frame(cx);
                assert!(window.try_find("voice-plugin").is_none());
                assert!(window.try_find(("plugin-official-card", 0usize)).is_none());
                assert!(window.try_find(("plugin-workspace-card", 0usize)).is_none());
                let on_label = accessible(window, ("plugin-toggle", 0usize));
                let off_label = accessible(window, ("plugin-toggle", 1usize));
                assert!(on_label.contains("Turn off"), "{on_label}");
                assert!(off_label.contains("Turn on"), "{off_label}");
                assert!(accessible(window, ("plugin-card", 0usize)).contains("On"));
                assert!(accessible(window, ("plugin-card", 1usize)).contains("Off"));
                card_inside_column(
                    window,
                    cx,
                    ("plugin-card", 0usize),
                    ("plugin-card-summary", 0usize),
                    ("plugin-toggle", 0usize),
                );
                card_inside_column(
                    window,
                    cx,
                    ("plugin-card", 1usize),
                    ("plugin-card-summary", 1usize),
                    ("plugin-toggle", 1usize),
                );
                card_inside_column(
                    window,
                    cx,
                    ("plugin-catalog-entry", 0usize),
                    ("plugin-catalog-summary", 0usize),
                    ("plugin-install", 0usize),
                );
                // The ways to add wait behind one button, so the list stays calm.
                assert!(window.try_find("plugin-add-github").is_none());
                reveal(window, "plugin-add-toggle", cx);
                window.click("plugin-add-toggle", cx);
                window.render_frame(cx);
                assert!(window.try_find("plugin-add-github").is_some());
                assert!(window.try_find("plugin-add-folder").is_some());
                assert!(window.try_find("plugin-add-catalog").is_some());
                assert!(window.try_find(("plugin-card", 0usize)).is_some());
                reveal(window, "plugin-add-toggle", cx);
                window.click("plugin-add-toggle", cx);
                window.render_frame(cx);
                assert!(window.try_find("plugin-add-github").is_none());
                window.remove_window();
            })
            .unwrap();
        }
    }
}

#[gpui_kit::test]
fn a_search_with_no_match_explains_and_hides_the_cards(cx: &mut TestAppContext) {
    let (window, _commands, _events) = plugins_window(cx, (1280., 800., 100), ThemeMode::Light);
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find(("plugin-official-card", 0usize)).is_some());
        reveal(window, "plugin-search", cx);
        window.click("plugin-search", cx);
        window.input("zzzz-no-such-plugin", cx);
        window.render_frame(cx);
        assert!(window.try_find(("plugin-official-card", 0usize)).is_none());
        assert!(window.try_find(("plugin-workspace-card", 0usize)).is_none());
        let explanation = accessible(window, "plugin-no-match");
        assert!(explanation.contains("No matching plugins"), "{explanation}");
        assert!(window.try_find("plugin-search").is_some());
        window.remove_window();
    })
    .unwrap();
}

#[gpui_kit::test]
fn search_stays_visible_with_no_plugins_and_with_fewer_than_four(cx: &mut TestAppContext) {
    for sizing in SIZES {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let (window, _commands, events) = plugins_window(cx, sizing, mode);
            cx.run_until_parked();
            cx.update_window(window.into(), |_, window, cx| {
                window.render_frame(cx);
                window.render_frame(cx);
                assert!(
                    window.try_find("plugin-search").is_some(),
                    "search is on the page before any plugin is installed"
                );
                assert_filter_count(window, "plugin-tab-yours", 0);
                // With nothing added yet, Your plugins opens on the ways to add one.
                reveal(window, "plugin-add-github", cx);
            })
            .unwrap();
            let installed = (0..3)
                .map(|index| {
                    let mut plugin = github_plugin();
                    plugin.entry.id = format!("test.helper-{index}");
                    plugin.entry.title = format!("Helper {index}");
                    plugin.entry.description = format!("Helps with job {index}.");
                    plugin
                })
                .collect();
            events
                .send_blocking(Event::Plugins(PluginEvent::Loaded(PluginLibrary {
                    catalog_url: None,
                    installed,
                })))
                .unwrap();
            cx.executor()
                .advance_clock(std::time::Duration::from_millis(16));
            cx.run_until_parked();
            cx.update_window(window.into(), |_, window, cx| {
                window.render_frame(cx);
                assert!(
                    window.try_find("plugin-search").is_some(),
                    "search stays when fewer than four plugins are installed"
                );
                assert_filter_count(window, "plugin-tab-yours", 3);
                reveal(window, "plugin-search", cx);
                window.remove_window();
            })
            .unwrap();
        }
    }
}

#[gpui_kit::test]
fn voice_turns_on_from_its_single_plugins_card(cx: &mut TestAppContext) {
    use sovra_core::voice::{VoiceCommand, VoiceEvent, VoiceState};

    let (window, commands, events) = plugins_window(cx, (1280., 800., 100), ThemeMode::Dark);
    events
        .send_blocking(Event::Voice(VoiceEvent::Changed(VoiceState {
            supported: true,
            installed: true,
            enabled: false,
            ..VoiceState::default()
        })))
        .unwrap();
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(16));
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.render_frame(cx);
        let voice = accessible(window, "plugin-voice-card");
        assert!(voice.contains("Voice") && voice.contains("Off"), "{voice}");
        assert!(window.try_find("voice-plugin").is_some());
        assert!(window.try_find("plugin-installed-voice").is_none());
        assert!(window.try_find("plugin-voice-toggle").is_none());
        reveal(window, "plugin-tab-yours", cx);
        window.click("plugin-tab-yours", cx);
        window.render_frame(cx);
        assert!(
            window.try_find("voice-plugin").is_none(),
            "Your plugins does not show Voice a second time"
        );
        reveal(window, "plugin-tab-official", cx);
        window.click("plugin-tab-official", cx);
        window.render_frame(cx);
        assert!(window.try_find("voice-plugin").is_some());
        reveal(window, "voice-enable", cx);
        window.click("voice-enable", cx);
        window.remove_window();
    })
    .unwrap();
    assert!(
        std::iter::from_fn(|| commands.try_recv().ok())
            .any(|command| { matches!(command, Command::Voice(VoiceCommand::SetEnabled(true))) }),
        "Turn on Voice sends the existing voice command"
    );
}

/// One search box narrows plugins you have and a loaded catalog in the same pass.
#[gpui_kit::test]
fn search_narrows_installed_plugins_and_catalog_entries_together(cx: &mut TestAppContext) {
    let entry = PluginEntry::for_package(
        "https://example.github.io/plugins/package.json".into(),
        include_bytes!("../../../../examples/plugins/packages/weekly-planning-1.0.0.json"),
    )
    .unwrap();
    let library = || {
        let mut installed = github_plugin();
        installed.entry.id = "test.letters".into();
        installed.entry.title = "Letter helper".into();
        installed.entry.description = "Helps you write a letter.".into();
        PluginLibrary {
            catalog_url: None,
            installed: vec![installed],
        }
    };
    let catalog = || PluginCatalog {
        schema_version: 1,
        plugins: vec![entry.clone()],
        next: None,
        previous: None,
    };
    for (query, installed_visible, catalog_visible) in
        [("letter", true, false), ("weekly", false, true)]
    {
        let (window, _commands, events) = plugins_window(cx, (1280., 800., 100), ThemeMode::Light);
        events
            .send_blocking(Event::Plugins(PluginEvent::Loaded(library())))
            .unwrap();
        events
            .send_blocking(Event::Plugins(PluginEvent::Catalog {
                url: "https://example.github.io/plugins/catalog.json".into(),
                catalog: catalog(),
            }))
            .unwrap();
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(16));
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            window.render_frame(cx);
            reveal(window, "plugin-tab-yours", cx);
            window.click("plugin-tab-yours", cx);
            reveal(window, "plugin-search", cx);
            window.click("plugin-search", cx);
            window.input(query, cx);
            window.render_frame(cx);
            assert_eq!(
                window.try_find(("plugin-card", 0usize)).is_some(),
                installed_visible,
                "installed cards for {query}"
            );
            assert_eq!(
                window.try_find(("plugin-catalog-entry", 0usize)).is_some(),
                catalog_visible,
                "catalog entries for {query}"
            );
            assert!(
                window.try_find(("plugin-official-card", 0usize)).is_none(),
                "Sovra-made cards hide when the search misses them ({query})"
            );
            window.remove_window();
        })
        .unwrap();
    }
}

/// A plugin being made can be added from its folder through the system's folder
/// chooser, and its card says where it came from and offers Check for update.
#[gpui_kit::test]
fn a_plugin_folder_on_this_computer_is_added_through_the_folder_chooser(cx: &mut TestAppContext) {
    for sizing in SIZES {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let (window, commands, events) = plugins_window(cx, sizing, mode);
            cx.update_window(window.into(), |_, window, cx| {
                window.render_frame(cx);
                reveal(window, "plugin-folder-choose", cx);
                let card = window.find("plugin-add-folder").bounds();
                let button = window.find("plugin-folder-choose").bounds();
                assert!(
                    button.right() <= card.right(),
                    "Choose folder fits its card at {sizing:?}"
                );
                window.click("plugin-folder-choose", cx);
            })
            .unwrap();
            cx.run_until_parked();
            assert!(cx.did_prompt_for_paths(), "the folder chooser opens");
            let chosen = std::env::temp_dir().join("lucky-dice");
            let answer = chosen.clone();
            cx.simulate_path_prompt_response(move |options| {
                assert!(options.directories && !options.files && !options.multiple);
                Some(vec![answer])
            });
            cx.run_until_parked();
            assert!(
                std::iter::from_fn(|| commands.try_recv().ok()).any(|command| matches!(
                    &command,
                    Command::Plugins(PluginCommand::AddFromFolder { directory }) if *directory == chosen
                )),
                "the chosen folder is added"
            );

            let mut plugin = github_plugin();
            plugin.github = None;
            plugin.catalog_url =
                sovra_core::plugins::folder_source(&chosen).expect("absolute folder");
            let id = plugin.entry.id.clone();
            events
                .send_blocking(Event::Plugins(PluginEvent::Loaded(PluginLibrary {
                    catalog_url: None,
                    installed: vec![plugin],
                })))
                .unwrap();
            cx.executor()
                .advance_clock(std::time::Duration::from_millis(16));
            cx.run_until_parked();
            cx.update_window(window.into(), |_, window, cx| {
                window.render_frame(cx);
                let label = accessible(window, ("plugin-card", 0usize));
                assert!(label.ends_with("On this computer"), "{label}");
                assert!(!label.contains("GitHub"), "{label}");
                assert!(
                    !label.contains(".."),
                    "one full stop between parts: {label}"
                );
                reveal(window, ("plugin-check-update", 0usize), cx);
                window.click(("plugin-check-update", 0usize), cx);
                window.remove_window();
            })
            .unwrap();
            assert!(std::iter::from_fn(|| commands.try_recv().ok()).any(|command| matches!(
                &command,
                Command::Plugins(PluginCommand::CheckForUpdate { id: checked }) if *checked == id
            )));
        }
    }
}

/// Two tabs instead of a row of chips: Made by Sovra first, Your plugins second.
/// The ways to add wait behind one button and close once the plugin is added.
#[gpui_kit::test]
fn adding_a_plugin_closes_the_ways_to_add_and_shows_it_in_your_plugins(cx: &mut TestAppContext) {
    for sizing in SIZES {
        let (window, _commands, events) = plugins_window(cx, sizing, ThemeMode::Light);
        let first = github_plugin();
        events
            .send_blocking(Event::Plugins(PluginEvent::Loaded(PluginLibrary {
                catalog_url: None,
                installed: vec![first.clone()],
            })))
            .unwrap();
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(16));
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find(("plugin-official-card", 0usize)).is_some());
            assert!(window.try_find("plugin-add-toggle").is_none());
            reveal(window, "plugin-tab-yours", cx);
            window.click("plugin-tab-yours", cx);
            reveal(window, "plugin-add-toggle", cx);
            window.click("plugin-add-toggle", cx);
            reveal(window, "plugin-folder-choose", cx);
            reveal(window, "plugin-github-address", cx);
            window.click("plugin-github-address", cx);
            window.input("owner/dice", cx);
            reveal(window, "plugin-github-add", cx);
            window.click("plugin-github-add", cx);
        })
        .unwrap();
        let mut second = github_plugin();
        second.entry.id = "io.github.owner.dice".into();
        second.entry.title = "owner/dice".into();
        let package: sovra_core::plugins::PluginPackage = serde_json::from_slice(include_bytes!(
            "../../../../examples/plugins/packages/weekly-planning-1.0.0.json"
        ))
        .unwrap();
        events
            .send_blocking(Event::Plugins(PluginEvent::Added {
                id: second.entry.id.clone(),
                package,
                left_out: Vec::new(),
                enabled: false,
            }))
            .unwrap();
        events
            .send_blocking(Event::Plugins(PluginEvent::Loaded(PluginLibrary {
                catalog_url: None,
                installed: vec![first.clone(), second],
            })))
            .unwrap();
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(16));
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            assert!(
                window.try_find("plugin-add-github").is_none(),
                "the ways to add close after an add"
            );
            assert!(window.try_find(("plugin-official-card", 0usize)).is_none());
            assert_filter_count(window, "plugin-tab-yours", 2);
            window.remove_window();
        })
        .unwrap();
    }
}
/// Regression: pasting `git@github.com:…` and pressing Enter did nothing visible.
/// Enter must send the add, and the answer must appear inside the GitHub card, not
/// at the top of a page scrolled far above it.
#[gpui_kit::test]
fn github_add_answers_next_to_the_address_box_and_enter_submits(cx: &mut TestAppContext) {
    for (width, height, scale) in [(640., 420., 100), (2560., 1440., 200)] {
        let (client, commands, events) = Client::loopback();
        cx.update(|cx| {
            sovra_ui::init(client, cx);
            design::set_interface_scale(
                sovra_core::models::InterfaceScale::from_percent(scale),
                cx,
            );
        });
        let window = cx.open_window(size(px(width), px(height)), |window, cx| {
            let shell = cx.new(|cx| Shell::new(0, window, cx));
            shell.update(cx, |shell, cx| {
                shell.select_tab(sovra_core::NavTab::Plugins, cx);
            });
            Root::new(shell, window, cx)
        });
        let ssh = "git@github.com:owner/writing-skills.git";
        cx.update_window(window.into(), |_, window, cx| {
            reveal(window, "plugin-github-address", cx);
            window.click("plugin-github-address", cx);
            window.input(ssh, cx);
            window.press("enter", cx);
        })
        .unwrap();
        assert!(
            std::iter::from_fn(|| commands.try_recv().ok()).any(|command| matches!(
                command,
                Command::Plugins(PluginCommand::AddFromGitHub { address }) if address == ssh
            )),
            "Enter in the GitHub address box sends Add from GitHub"
        );
        events
            .send_blocking(Event::Plugins(PluginEvent::Error(
                "That repository could not be read.".into(),
            )))
            .unwrap();
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(16));
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| {
            reveal(window, "plugin-notice", cx);
            let card = window.find("plugin-add-github").bounds();
            let notice = window.find("plugin-notice").bounds();
            assert!(
                notice.top() >= card.top() && notice.bottom() <= card.bottom(),
                "the problem is shown inside the GitHub card"
            );
            let hero = window.find("plugins-hero").bounds();
            assert!(
                notice.top() > hero.bottom(),
                "the problem is not drawn at the top of the page"
            );
        })
        .unwrap();
    }
}

/// After a plugin of your own is added, turning it on is one click: a plugin with
/// code shows what its code can reach with **Allow and turn on** straight away.
#[gpui_kit::test]
fn a_plugin_you_add_is_one_click_from_on(cx: &mut TestAppContext) {
    for sizing in SIZES {
        let (window, commands, events) = plugins_window(cx, sizing, ThemeMode::Light);
        cx.update_window(window.into(), |_, window, cx| {
            reveal(window, "plugin-github-address", cx);
            window.click("plugin-github-address", cx);
            window.input("Sovra-AI/SovraHarness", cx);
            reveal(window, "plugin-github-add", cx);
            window.click("plugin-github-add", cx);
            window.render_frame(cx);
            let notice = accessible(window, "plugin-notice");
            assert!(notice.contains("Adding Sovra-AI/SovraHarness"), "{notice}");
        })
        .unwrap();
        let (plugin, package) = code_plugin();
        events
            .send_blocking(Event::Plugins(PluginEvent::Added {
                id: plugin.entry.id.clone(),
                package: package.clone(),
                left_out: Vec::new(),
                enabled: false,
            }))
            .unwrap();
        events
            .send_blocking(Event::Plugins(PluginEvent::Loaded(PluginLibrary {
                catalog_url: None,
                installed: vec![plugin.clone()],
            })))
            .unwrap();
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(16));
        cx.run_until_parked();
        // The reload forgets what its code reaches; Sovra asks again by itself.
        assert!(
            std::iter::from_fn(|| commands.try_recv().ok()).any(|command| matches!(
                command,
                Command::Plugins(PluginCommand::Inspect { id }) if id == plugin.entry.id
            ))
        );
        events
            .send_blocking(Event::Plugins(PluginEvent::Details {
                id: plugin.entry.id.clone(),
                package,
            }))
            .unwrap();
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(16));
        cx.run_until_parked();
        // The "Added" pop-up fades by itself after a few seconds.
        cx.executor()
            .advance_clock(std::time::Duration::from_secs(10));
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("plugin-add-github").is_none());
            reveal(window, ("plugin-code-allow", 0usize), cx);
            window.click(("plugin-code-allow", 0usize), cx);
            window.remove_window();
        })
        .unwrap();
        assert!(
            std::iter::from_fn(|| commands.try_recv().ok()).any(|command| matches!(
                command,
                Command::Plugins(PluginCommand::AllowCode { id, .. }) if id == plugin.entry.id
            ))
        );
    }
}

/// Sovra's own plugins stay under Made by Sovra, even once installed; Your plugins
/// holds only what you added. **Manage** opens an installed one's full controls.
#[gpui_kit::test]
fn sovra_plugins_and_your_plugins_stay_apart(cx: &mut TestAppContext) {
    for sizing in SIZES {
        let (window, _commands, events) = plugins_window(cx, sizing, ThemeMode::Dark);
        let (pool, _) = pool();
        let (official, _) = installed_official(pool, true);
        let mine = github_plugin();
        events
            .send_blocking(Event::Plugins(PluginEvent::Loaded(PluginLibrary {
                catalog_url: None,
                installed: vec![official, mine],
            })))
            .unwrap();
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(16));
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            assert_filter_count(window, "plugin-tab-yours", 1);
            reveal(window, "plugin-tab-yours", cx);
            window.click("plugin-tab-yours", cx);
            window.render_frame(cx);
            let card = accessible(window, ("plugin-card", 0usize));
            assert!(card.contains("owner/writing-skills"), "{card}");
            assert!(window.try_find(("plugin-card", 1usize)).is_none());
            reveal(window, "plugin-tab-official", cx);
            window.click("plugin-tab-official", cx);
            reveal(window, ("plugin-official-manage", pool), cx);
            window.click(("plugin-official-manage", pool), cx);
            window.render_frame(cx);
            let managed = 10_000 + pool;
            reveal(window, ("plugin-remove", managed), cx);
            reveal(window, ("plugin-toggle", managed), cx);
            reveal(window, ("plugin-official-back", pool), cx);
            window.click(("plugin-official-back", pool), cx);
            window.render_frame(cx);
            assert!(window.try_find(("plugin-official-card", pool)).is_some());
            window.remove_window();
        })
        .unwrap();
    }
}

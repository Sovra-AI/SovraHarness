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
                for id in ["plugin-workspace-back", "plugin-workspace-reopen"] {
                    let bounds = window.find(id).bounds();
                    assert!(bounds.left() >= px(0.) && bounds.right() <= px(width));
                    assert!(bounds.top() >= px(0.) && bounds.bottom() <= px(height));
                }
                for trigger in ["plugin-workspace-back", "plugin-workspace-reopen"] {
                    window.click(trigger, cx);
                    window.render_frame(cx);
                    for id in ["plugin-workspace-confirm-exit", "plugin-workspace-keep"] {
                        let bounds = window.find(id).bounds();
                        assert!(bounds.size.width > px(0.) && bounds.size.height > px(0.));
                        assert!(
                            bounds.left() >= px(0.) && bounds.right() <= px(width),
                            "{id} is outside the window after {trigger} at {scale}% {mode:?}: {bounds:?}"
                        );
                        assert!(
                            bounds.top() >= px(0.) && bounds.bottom() <= px(height),
                            "{id} is outside the window after {trigger} at {scale}% {mode:?}: {bounds:?}"
                        );
                    }
                    assert!(window.try_find("plugin-workspace-view").is_none());
                    window.click("plugin-workspace-keep", cx);
                    window.render_frame(cx);
                    assert!(window.try_find("plugin-workspace-view").is_some());
                    assert!(window.find(trigger).bounds().size.width > px(0.));
                }
                window.remove_window();
            })
            .unwrap();
        }
    }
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
    for _ in 0..60 {
        window.render_frame(cx);
        let pane = window.find(pane_id).bounds();
        let target = window.find(id.clone()).bounds();
        assert!(
            target.left() >= pane.left() && target.right() <= pane.right(),
            "plugin control overflows horizontally"
        );
        if target.top() >= pane.top() && target.bottom() <= pane.bottom() {
            return;
        }
        let delta = if target.top() < pane.top() {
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
    panic!("plugin control must be reachable");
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
    for (width, height, scale) in [(640., 420., 100), (2560., 1440., 100), (640., 420., 200)] {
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
    for (width, height, scale) in [(640., 420., 100), (2560., 1440., 100), (640., 420., 200)] {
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

const SIZES: [(f32, f32, u16); 3] = [(640., 420., 100), (2560., 1440., 100), (640., 420., 200)];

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
    cx.update_window(window.into(), |_, window, cx| {
        reveal(window, ("plugin-remove", 0usize), cx);
        window.click(("plugin-remove", 0usize), cx);
    })
    .unwrap();
    events
        .send_blocking(Event::Plugins(PluginEvent::Details { id, package }))
        .unwrap();
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        reveal(window, ("plugin-cleanup-copy", 0usize), cx);
        window.click(("plugin-cleanup-copy", 0usize), cx);
        let copied = cx.read_from_clipboard().unwrap().text().unwrap();
        assert!(copied.contains("Stop the test worker on each computer."));
        assert!(copied.contains("Worker dashboard (https://example.com/mcp)"));
        reveal(window, ("plugin-cleanup-chat", 0usize), cx);
        window.click(("plugin-cleanup-chat", 0usize), cx);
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
fn the_two_ways_to_add_sit_side_by_side_only_when_they_fit(cx: &mut TestAppContext) {
    for sizing in SIZES {
        let (window, _commands, _events) = plugins_window(cx, sizing, ThemeMode::Light);
        cx.update_window(window.into(), |_, window, cx| {
            // The first frame measures the column; the second lays out for it.
            window.render_frame(cx);
            reveal(window, "plugin-github-add", cx);
            let github = window.find("plugin-add-github").bounds();
            let catalog = window.find("plugin-add-catalog").bounds();
            let wide = sizing.0 > 2000.;
            if wide {
                assert!(
                    catalog.left() > github.right(),
                    "wide windows put the catalog beside GitHub"
                );
            } else {
                assert!(
                    catalog.left() <= github.left(),
                    "narrow windows stack the two ways"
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
    for (width, height, scale) in [(640., 420., 100), (2560., 1440., 100), (640., 420., 200)] {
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

        events
            .send_blocking(Event::Plugins(PluginEvent::Details {
                id: plugin.entry.id.clone(),
                package: package.clone(),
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
                // Once on, the card is short: no long description, just what to do next.
                assert!(window.try_find(("plugin-official-about", pool)).is_none());
                // It is also listed with the plugins you have, under its everyday name.
                assert!(window.try_find(("plugin-card", 0usize)).is_some());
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

/// The official plugin that works through an online service (Supabase), and its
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
        cx.update_window(window.into(), |_, window, cx| {
            // Once on, connecting the account is the first step, before the next steps.
            reveal(window, ("plugin-official-connect", index), cx);
            assert!(window.try_find(("plugin-official-try", index)).is_some());
            window.click(("plugin-official-connect", index), cx);
            assert_eq!(
                shell.read(cx).workspace().active_tab,
                sovra_core::NavTab::Connections,
                "Connect opens the Connections page"
            );
        })
        .unwrap();
        while commands.try_recv().is_ok() {}
        cx.update_window(window.into(), |_, window, cx| {
            // The form is filled in: one press of Connect asks for exactly this service.
            reveal_in(window, "connections-scroll", "mcp-connect", cx);
            assert_ne!(window.find("mcp-connect").disabled(), Some(true));
            window.click("mcp-connect", cx);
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
                sovra_core::NavTab::Chat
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
            // Under Your plugins it says who made it, never a commit ID.
            let label = window
                .find(("plugin-card", 0usize))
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

//! GPUI views — the only crate that depends on `gpui-kit`.
//!
//! The UI reaches the runtime exclusively through the [`RuntimeClient`] global
//! (a [`sovra_runtime::Client`]); it never blocks and never touches tokio.

mod advanced_signin;
mod agui_widgets;
mod ai_tiers_view;
mod app_menu;
mod artifact_highlight;
mod artifacts_view;
mod assets;
mod chat_group;
mod chat_history_view;
mod chat_share;
mod chat_view;
mod code_panel;
mod code_view;
mod composer;
mod connections_view;
mod decisions_view;
pub mod design;
mod development_launch;
mod development_view;
mod file_index_view;
mod follow_end;
mod github_card;
mod google_card;
mod group_share_sheet;
mod groups_view;
mod keyboard;
mod knowledge_explorer;
mod knowledge_map;
mod knowledge_review;
mod knowledge_view;
mod leaving;
mod login;
mod map_view;
mod markdown_segments;
mod media_lightbox;
mod memory_view;
mod message_review;
mod microsoft_card;
mod microsoft_setup;
mod model_connection_editor;
mod model_details;
mod model_home;
mod models_view;
mod native_surface;
mod near_rows;
mod notebooklm_card;
mod notifications_view;
mod onboarding_bar;
#[cfg(test)]
mod page_costs;
mod phone_install_view;
mod phone_words;
mod plugin_browser;
mod plugin_workspace;
mod pool_card;
mod project_prep;
mod projects_view;
mod raspberry_pi_gpio_view;
mod raspberry_pi_pairing_view;
mod raspberry_pi_view;
mod records_view;
mod remote_control_view;
mod research_view;
#[cfg(test)]
mod review_tests;
mod schedules_view;
mod screen_pane;
mod screen_questions;
mod security_settings;
mod server_settings;
mod service_connect_view;
mod service_workflows_view;
mod settings_view;
mod shell;
mod side_pane;
mod sidebar;
mod silent_copy;
mod skill_help;
mod skill_library;
mod skill_menu;
mod storage_view;
mod system_notices;
mod team_view;
mod terminal_card;
mod terminal_settings;
mod training_view;
mod unlock;
mod unsent;
mod welcome;
mod widgets;
mod window_bound;
mod window_host;
mod work_log;
mod workflow_needs;
pub mod workflow_panel;
mod workflow_plan_card;
mod workflow_shortcuts;
mod workflows_view;

use gpui_kit::{App, Global};
use sovra_runtime::Client;

pub use artifact_highlight::{
    SavedWorkHighlight, saved_work_highlight_calls, take_saved_work_highlight,
};
pub use development_launch::DevelopmentLaunch;
pub use models_view::ModelsView;
pub use shell::Shell;
pub use silent_copy::{SilentActions, SilentStep, SilentView, run_silent};
pub use window_host::{Phase, phase as window_phase, show as show_window, start};

const PRODUCT_NAME: &str = "SovraHarness";
/// The name people see on the window, matching the sidebar brand.
const WINDOW_BRAND: &str = "Sovra";

/// The runtime handle, installed once as a GPUI global so any view can reach it with
/// `cx.global::<RuntimeClient>()`.
#[derive(Debug, Clone)]
pub struct RuntimeClient(pub Client);

impl Global for RuntimeClient {}

/// Runs the desktop UI on the current (main) thread until the user quits.
pub fn run(client: Client, session_namespace: u128, launcher: Option<DevelopmentLaunch>) {
    let app = gpui_kit::application().with_assets(assets::Assets);
    // macOS: the Dock icon of a Sovra whose window is closed.
    app.on_reopen(|cx| {
        if cx.has_global::<window_host::AppWindow>() {
            show_window(cx);
        }
    });
    app.run(move |cx| {
        // Windows shows an app's notifications only under the identity its
        // Start menu shortcut carries; the installer names it after the package.
        #[cfg(target_os = "windows")]
        cx.set_app_identity("velopack.SovraHarness", PRODUCT_NAME);
        init(client, cx);
        if let Some(launcher) = launcher {
            cx.set_global(launcher);
        }
        start(session_namespace, cx);
    });
}

/// Registers globals, actions, key bindings and menus. Tests call this too.
pub fn init(client: Client, cx: &mut App) {
    gpui_kit::init(cx);
    design::init(cx);
    code_view::init(cx);
    window_bound::init(cx);
    window_host::init(cx);
    system_notices::init(cx);
    cx.set_global(RuntimeClient(client));
    cx.on_app_quit(|cx| {
        window_host::drop_web_pages(cx);
        let client = cx.global::<RuntimeClient>().0.clone();
        // Already asked when Sovra left by itself; this is for the system ending it.
        if window_phase(cx) != Phase::Left {
            let _ = client.send(sovra_core::Command::Shutdown);
        }
        // Where the event loop never returns (macOS exits from the terminate
        // callback), this hook is the only wait the runtime gets. GPUI bounds
        // the wait, so a slow drain cannot hold the quit.
        client.stopped()
    })
    .detach();
    app_menu::init(PRODUCT_NAME, cx);
}

mod voice_view;

//! The browser's real DOM controls projected into the existing bounded development
//! tools. The script is fixed host code; callers can never evaluate JavaScript.
use super::WorkspaceView;
use crate::development_view::Output;
use serde_json::Value;
use sovra_core::development::UiRequest;

#[cfg(debug_assertions)]
pub(super) const SCRIPT: &str = include_str!("development.js");

impl WorkspaceView {
    pub(crate) fn development_ready(&self) -> bool {
        cfg!(debug_assertions) && self.visible && self.loaded && self.browser.is_some()
    }

    pub(crate) fn development(
        &mut self,
        request: &UiRequest,
        generation: &str,
        native: Option<Value>,
    ) -> Result<Output, String> {
        request.validate().map_err(str::to_owned)?;
        if !cfg!(debug_assertions) || !self.visible || !self.loaded {
            return Err("The workspace is not ready for development controls.".into());
        }
        let namespace = format!("{generation}:workspace:{}", self.session);
        match request {
            UiRequest::AttachPhoto { .. } => {
                return Err("Photos require a paired phone and an open chat.".into());
            }
            UiRequest::OpenProjectChat { .. }
            | UiRequest::SendChat { .. }
            | UiRequest::SendCode { .. } => {
                return Err("Direct chat and code actions require a paired phone.".into());
            }
            UiRequest::Click { target } | UiRequest::Scroll { target, .. }
                if !target.starts_with(&format!("{namespace}:")) =>
            {
                return Err("Inspect the current workspace before acting.".into());
            }
            UiRequest::Screenshot {} => {
                return Err("Browser screenshots are not available through this renderer.".into());
            }
            UiRequest::Drag { .. } => {
                return Err("Dragging is not available in a plugin page.".into());
            }
            UiRequest::Click { .. } => self.development_focus = true,
            UiRequest::Inspect {}
            | UiRequest::Scroll { .. }
            | UiRequest::Type { .. }
            | UiRequest::Key { .. } => {}
        }
        let request = serde_json::to_string(request).map_err(|_| "Could not encode UI request.")?;
        let namespace =
            serde_json::to_string(&namespace).map_err(|_| "Could not encode UI scope.")?;
        let origin = self.development_origin;
        let (sent, received) = std::sync::mpsc::sync_channel(1);
        self.browser
            .as_ref()
            .ok_or("The workspace browser is unavailable.")?
            .evaluate_script_with_callback(
                &format!("window.__sovraDevelopment({request},{namespace})"),
                move |value| {
                    let result = if value.len() <= 256 * 1024 {
                        Ok(value)
                    } else {
                        Err("The workspace observation exceeded its limit.".into())
                    };
                    let _ = sent.try_send(result);
                },
            )
            .map_err(|_| "The workspace could not receive UI input.")?;
        Ok(Output::Browser {
            received,
            native,
            origin,
        })
    }

    pub(crate) fn development_focused(&self) -> bool {
        self.development_focus
    }
    pub(crate) fn clear_development_focus(&mut self) {
        self.development_focus = false;
    }
}

//! Development controls and live native UI observation. Inputs use GPUI dispatch.
use crate::{
    RuntimeClient,
    design::{self, SovraStyled as _, TextRole},
    models_view::{ModelsView, caption},
    settings_view::settings_section,
};
use gpui_kit::component::{ActiveTheme as _, checkbox::Checkbox};
use gpui_kit::test::{ElementSnapshot, TestEventExt as _, TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{
    App, Context, InputEvent as _, InteractiveElement as _, IntoElement, Keystroke, MouseButton,
    ParentElement as _, Role, ScrollDelta, ScrollEvent, StatefulInteractiveElement as _,
    Styled as _, TestSupportExt as _, Window, point,
};
use serde_json::{Value, json};
use sovra_core::{
    Command,
    development::{DevelopmentCommand, LabelBudget, MAX_ELEMENTS, UiRequest},
};

impl ModelsView {
    pub(crate) fn render_development_section(
        &self,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let enabled = self.development.enabled;
        let status_text = if enabled {
            "On · local testing access is enabled"
        } else {
            "Off · coding assistants cannot control Sovra"
        };
        settings_section("settings-development", "Development mode", "Let coding assistants inspect and test this app through a local MCP connection. They can operate real controls and change your data. Use a test workspace for destructive tests.", cx)
            .child(Checkbox::new("development-mode-toggle").cursor_pointer().label("Enable development mode").checked(enabled)
                .on_click(cx.listener(|view, checked: &bool, _, cx| {
                    if crate::remote_control_view::is_remote_input(cx) {
                        view.development.error =
                            Some("Change this setting directly on your computer.".into());
                        cx.notify();
                        return;
                    }
                    // Close the UI gate synchronously; queued input cannot overtake the off switch.
                    view.development.enabled = *checked;
                    if !checked { view.development.generation = None; }
                    let _ = cx.global::<RuntimeClient>().0.send(Command::Development(DevelopmentCommand::SetEnabled(*checked)));
                    cx.notify();
                })))
            .child(
                caption(status_text, cx)
                    .id("development-status")
                    .test_support()
                    .role(Role::Status)
                    .aria_label(status_text),
            )
            .child(gpui_kit::div().min_w_0().sovra_text(TextRole::Caption, cx).child("Connect with this command (stdio MCP):"))
            .child(
                gpui_kit::div()
                    .id("development-command")
                    .test_support()
                    .role(Role::Note)
                    .aria_label(self.development.connection_command.clone())
                    .w_full()
                    .min_w_0()
                    .truncate()
                    .sovra_text(TextRole::Caption, cx)
                    .child(self.development.connection_command.clone()),
            )
            .child(design::button("development-copy-command", "Copy connection command", cx)
                .on_click(cx.listener(|view, _, _, cx| {
                    if crate::remote_control_view::decline_phone_action(
                        "Copy the connection command directly on your computer.", cx,
                    ) {
                        return;
                    }
                    cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(view.development.connection_command.clone()));
                })))
            .children(self.development.error.as_ref().map(|error| {
                caption(error.clone(), cx)
                    .id("development-error")
                    .test_support()
                    .role(Role::Alert)
                    .aria_label(error.clone())
                    .text_color(cx.theme().danger)
            }))
    }
}

fn target_id(element: &ElementSnapshot, generation: &str) -> String {
    format!("{generation}:{:?}", element.path())
}

/// Observation keeps the full layout box even when an ancestor clips it. Never
/// click the hidden centre of a partially visible button: another control may
/// occupy that position outside its scrolling pane.
fn observed_bounds(
    element: &ElementSnapshot,
    elements: &[ElementSnapshot],
    viewport: gpui_kit::Bounds<gpui_kit::Pixels>,
) -> gpui_kit::Bounds<gpui_kit::Pixels> {
    // Pickers paint their popup outside the button and its layout ancestors.
    // Only ancestors inside that popup constrain its controls.
    let popup = elements
        .iter()
        .filter(|parent| {
            parent.expanded() == Some(true)
                && parent.path().len() < element.path().len()
                && element.path().starts_with(parent.path())
        })
        .map(|parent| parent.path().len())
        .max()
        .unwrap_or(0);
    // The bell paints its list outside the title bar. Keep the bounds
    // of the panel and its scroll pane, excluding only the bar above it.
    let panel = element.path().iter().position(|id| {
        matches!(id, gpui_kit::ElementId::Name(name) if name.as_ref() == "notifications-panel")
    }).unwrap_or(0);
    elements
        .iter()
        .filter(|parent| {
            parent.path().len() > popup.max(panel)
                && parent.path().len() < element.path().len()
                && element.path().starts_with(parent.path())
        })
        .fold(element.bounds().intersect(&viewport), |bounds, parent| {
            bounds.intersect(&parent.bounds())
        })
}

fn target(window: &Window, id: &str, generation: &str) -> Result<ElementSnapshot, String> {
    let mut matches = window
        .elements()
        .into_iter()
        .filter(|element| target_id(element, generation) == id);
    let element = matches
        .next()
        .ok_or("Target is no longer present; inspect again.")?;
    if matches.next().is_some() {
        return Err("Target is ambiguous; inspect again.".into());
    }
    if !element.visible() || element.disabled() == Some(true) {
        return Err("Target is hidden or disabled; scroll it into view before acting.".into());
    }
    Ok(element)
}

pub(crate) enum Output {
    Data(Value),
    Image(image::RgbaImage),
    Browser {
        received: std::sync::mpsc::Receiver<Result<String, String>>,
        native: Option<Value>,
        origin: (f32, f32),
    },
}

impl Output {
    /// PNG compression stays off the UI thread.
    pub(crate) fn encode(self) -> Result<Value, String> {
        match self {
            Self::Data(value) => Ok(value),
            Self::Browser {
                received,
                native,
                origin,
            } => {
                let raw = received
                    .recv_timeout(std::time::Duration::from_secs(2))
                    .map_err(
                        |_| "The workspace did not answer. Inspect again before retrying input.",
                    )??;
                let mut reply: Value = serde_json::from_str(&raw)
                    .map_err(|_| "The workspace observation was unreadable.")?;
                if reply["ok"] != true {
                    return Err(reply["error"]
                        .as_str()
                        .unwrap_or("Workspace UI input failed.")
                        .chars()
                        .take(1024)
                        .collect());
                }
                let mut value = reply["value"].take();
                if let Some(mut native) = native {
                    let Some(browser) = value["elements"].as_array_mut() else {
                        return Err("The workspace observation was unreadable.".into());
                    };
                    browser.truncate(160);
                    for element in browser.iter_mut() {
                        for (axis, offset) in [("x", origin.0), ("y", origin.1)] {
                            let coordinate = element["bounds"][axis].as_f64().unwrap_or_default();
                            element["bounds"][axis] = json!(coordinate + f64::from(offset));
                        }
                    }
                    let mut elements = std::mem::take(browser);
                    if let Some(existing) = native["elements"].as_array_mut() {
                        elements.append(existing);
                    }
                    let total = elements.len();
                    elements.truncate(MAX_ELEMENTS);
                    native["elements"] = Value::Array(elements);
                    native["total"] = json!(total);
                    native["truncated"] = json!(
                        native["truncated"] == true
                            || value["truncated"] == true
                            || total > MAX_ELEMENTS
                    );
                    return Ok(native);
                }
                Ok(value)
            }
            Self::Image(image) => {
                use base64::Engine as _;
                let image = image::DynamicImage::ImageRgba8(image).thumbnail(1600, 1600);
                let mut bytes = std::io::Cursor::new(Vec::new());
                image
                    .write_to(&mut bytes, image::ImageFormat::Png)
                    .map_err(|_| "Could not encode screenshot")?;
                if bytes.get_ref().len() > 5 * 1024 * 1024 {
                    return Err("Screenshot exceeds its size limit.".into());
                }
                Ok(
                    json!({"png": base64::engine::general_purpose::STANDARD.encode(bytes.into_inner())}),
                )
            }
        }
    }
}

/// Set while a phone or a testing tool reads the window. Rows far out of sight say
/// what they are only in the frames drawn for that ([`page_is_read`]).
struct PageIsRead(bool);

impl gpui_kit::Global for PageIsRead {}

/// Whether this frame is drawn for a phone or a testing tool to read.
pub(crate) fn page_is_read(cx: &App) -> bool {
    cx.try_global::<PageIsRead>().is_some_and(|read| read.0)
}

/// Called with no borrowed view: rendering or dispatch may re-enter any entity.
pub(crate) fn execute(
    request: UiRequest,
    generation: &str,
    viewport: gpui_kit::Bounds<gpui_kit::Pixels>,
    window: &mut Window,
    cx: &mut App,
) -> Result<Output, String> {
    cx.set_global(PageIsRead(true));
    let output = perform(request, generation, viewport, window, cx);
    cx.set_global(PageIsRead(false));
    output
}

fn perform(
    request: UiRequest,
    generation: &str,
    viewport: gpui_kit::Bounds<gpui_kit::Pixels>,
    window: &mut Window,
    cx: &mut App,
) -> Result<Output, String> {
    request.validate().map_err(str::to_owned)?;
    window.render_frame(cx);
    // The test helper draws an observation without presenting it. Keep a native
    // frame pending so inspection cannot consume the person's screen update.
    window.refresh();
    let result = match request {
        UiRequest::Screenshot {} => {
            return window.render_to_image().map(Output::Image).map_err(|_| {
                "Screenshot capture is unavailable on this platform renderer.".into()
            });
        }
        UiRequest::Inspect {} => {
            let mut elements = window.elements();
            // Long pages must not crowd currently visible controls out of the budget.
            elements.sort_by_key(|element| !element.visible());
            let total = elements.len();
            // What is read (a reply, a change, command output) keeps far more text than
            // a control's name, within one allowance for the whole observation; what is
            // on screen is offered first.
            let mut labels = LabelBudget::default();
            let elements = elements.into_iter().take(MAX_ELEMENTS).map(|element| {
                let bounds = element.bounds();
                let role = element.role().map(|role| format!("{role:?}"));
                let composer_action = element.path().iter().rev().find_map(|id| {
                    use gpui_kit::ElementId;
                    let name = match id {
                        ElementId::Name(name) | ElementId::NamedInteger(name, _) => name.as_ref(),
                        _ => return None,
                    };
                    match name {
                        "composer-options" => Some("options"),
                        "composer-send-btn" => Some("send"),
                        "composer-team-mode" => Some("helpers"),
                        "attachment-choose-model" => Some("picture_model"),
                        "composer-thinking-option" => Some("thinking"),
                        "composer-add-files" => Some("files"),
                        "remove-attachment" => Some("remove"),
                        _ => None,
                    }
                });
                json!({
                    "chat_message_index": element.path().last().and_then(|id| match id {
                        gpui_kit::ElementId::NamedInteger(name, index) if matches!(name.as_ref(), "user-text" | "assistant-answer") => Some(*index),
                        _ => None,
                    }),
                    // A long reply is drawn in parts; a later part names its message too.
                    "chat_segment_index": element.path().last().and_then(|id| match id {
                        gpui_kit::ElementId::NamedInteger(name, index) if name.as_ref() == "assistant-segment" => Some(*index / 100_000),
                        _ => None,
                    }),
                    "composer_action": composer_action,
                    "target": target_id(&element, generation), "label": element.label().map(|label| labels.bound(role.as_deref(), label)),
                    "role": role,
                    "visible": element.visible(), "disabled": element.disabled(),
                    "checked": element.checked(), "selected": element.selected(), "expanded": element.expanded(),
                    "bounds": {"x": f32::from(bounds.origin.x), "y": f32::from(bounds.origin.y), "width": f32::from(bounds.size.width), "height": f32::from(bounds.size.height)}
                })
            }).collect::<Vec<_>>();
            // Native accessibility values can contain passwords/API keys. Omit all
            // input values by default; add explicitly reviewed safe diagnostics only.
            Ok(
                json!({"elements": elements, "total": total, "truncated": total > MAX_ELEMENTS, "input_values": "omitted for privacy", "appearance": if cx.theme().is_dark() { "dark" } else { "light" }, "interface_scale_percent": design::interface_scale(cx).percent()}),
            )
        }
        UiRequest::AttachPhoto { .. } => {
            return Err("Photos require a paired phone and an open chat.".into());
        }
        UiRequest::OpenProjectChat { .. }
        | UiRequest::SendChat { .. }
        | UiRequest::SendCode { .. } => {
            return Err("Direct chat and code actions require a paired phone.".into());
        }
        UiRequest::Click { target: id } => {
            let element = target(window, &id, generation)?;
            let bounds = observed_bounds(&element, &window.elements(), viewport);
            if bounds.size.width <= gpui_kit::Pixels::default()
                || bounds.size.height <= gpui_kit::Pixels::default()
            {
                return Err(
                    "Target is clipped by its pane; scroll it into view and inspect again.".into(),
                );
            }
            let position = bounds.center();
            window.pointer_move(position, None, cx);
            window.pointer_down(position, MouseButton::Left, cx);
            window.pointer_up(position, MouseButton::Left, cx);
            Ok(
                json!({"input_delivered": true, "next": "Inspect to verify the result; asynchronous work may still be running."}),
            )
        }
        UiRequest::Type { text } => {
            // Pre-validate every character before delivering any part of the input.
            let keys = text
                .chars()
                .map(|character| {
                    let value = character.to_string();
                    let mut key = Keystroke::parse_with_os(&value, cx.platform_info().os)
                        .map_err(|_| "Text contains an unsupported keystroke")?;
                    key.key_char = Some(value);
                    Ok::<_, &str>(key)
                })
                .collect::<Result<Vec<_>, _>>()?;
            for key in keys {
                if !window.dispatch_keystroke(key, cx) {
                    return Err("The focused control did not accept text. Inspect and focus an input before trying again; earlier characters may have been delivered.".into());
                }
            }
            window.render_frame(cx);
            window.refresh();
            Ok(json!({"input_delivered": true, "next": "Inspect to verify the result."}))
        }
        UiRequest::Key { key } => {
            Keystroke::parse_with_os(&key, cx.platform_info().os)
                .map_err(|_| "Invalid GPUI keystroke")?;
            window.press(&key, cx);
            Ok(json!({"input_delivered": true, "next": "Inspect to verify the result."}))
        }
        UiRequest::Drag {
            target: id,
            from,
            to,
        } => {
            let element = target(window, &id, generation)?;
            let bounds = observed_bounds(&element, &window.elements(), viewport);
            if bounds.size.width <= gpui_kit::Pixels::default()
                || bounds.size.height <= gpui_kit::Pixels::default()
            {
                return Err(
                    "Target is clipped by its pane; scroll it into view and inspect again.".into(),
                );
            }
            // Points are parts of what shows of the control, so a drag never
            // starts or ends outside it.
            let at = |[across, down]: [u16; 2]| {
                point(
                    bounds.left() + bounds.size.width * (f32::from(across) / 1000.),
                    bounds.top() + bounds.size.height * (f32::from(down) / 1000.),
                )
            };
            let (start, end) = (at(from), at(to));
            window.pointer_move(start, None, cx);
            window.pointer_down(start, MouseButton::Left, cx);
            for step in 1..=8_u8 {
                let part = f32::from(step) / 8.;
                window.pointer_move(
                    point(
                        start.x + (end.x - start.x) * part,
                        start.y + (end.y - start.y) * part,
                    ),
                    Some(MouseButton::Left),
                    cx,
                );
            }
            window.pointer_up(end, MouseButton::Left, cx);
            window.render_frame(cx);
            window.refresh();
            Ok(json!({"input_delivered": true, "next": "Inspect to verify the result."}))
        }
        UiRequest::Scroll { target: id, lines } => {
            let element = target(window, &id, generation)?;
            let bounds = observed_bounds(&element, &window.elements(), viewport);
            if bounds.size.width <= gpui_kit::Pixels::default()
                || bounds.size.height <= gpui_kit::Pixels::default()
            {
                return Err(
                    "Target is clipped by its pane; inspect its visible scrolling container."
                        .into(),
                );
            }
            let position = bounds.center();
            window.dispatch_event(
                ScrollEvent {
                    position,
                    delta: ScrollDelta::Lines(point(0., f32::from(lines))),
                    modifiers: window.modifiers(),
                    ..ScrollEvent::default()
                }
                .to_platform_input(),
                cx,
            );
            window.render_frame(cx);
            window.refresh();
            Ok(json!({"input_delivered": true, "next": "Inspect to discover visible controls."}))
        }
    };
    result.map(Output::Data)
}

/// Browser actions are available only in an explicitly enabled debug session.
/// Native chrome and its confirmation dialogs still use the ordinary dispatcher.
pub(crate) fn execute_with_workspace(
    request: UiRequest,
    generation: &str,
    workspace: Option<gpui_kit::Entity<crate::plugin_workspace::WorkspaceView>>,
    viewport: gpui_kit::Bounds<gpui_kit::Pixels>,
    window: &mut Window,
    cx: &mut App,
) -> Result<Output, String> {
    if cfg!(debug_assertions)
        && let Some(view) = workspace
    {
        let browser_target = match &request {
            UiRequest::Click { target } | UiRequest::Scroll { target, .. } => {
                target.starts_with(&format!("{generation}:workspace:"))
            }
            UiRequest::Type { .. } | UiRequest::Key { .. } => view.read(cx).development_focused(),
            UiRequest::Inspect {} => true,
            UiRequest::AttachPhoto { .. }
            | UiRequest::OpenProjectChat { .. }
            | UiRequest::SendChat { .. }
            | UiRequest::SendCode { .. }
            | UiRequest::Screenshot {}
            | UiRequest::Drag { .. } => false,
        };
        if browser_target {
            if !view.read(cx).development_ready() {
                return if matches!(request, UiRequest::Inspect {}) {
                    execute(request, generation, viewport, window, cx)
                } else {
                    Err("The workspace is still opening. Inspect before acting.".into())
                };
            }
            let native = if matches!(request, UiRequest::Inspect {}) {
                match execute(request.clone(), generation, viewport, window, cx)? {
                    Output::Data(value) => Some(value),
                    Output::Image(_) | Output::Browser { .. } => None,
                }
            } else {
                None
            };
            return view.update(cx, |view, _| view.development(&request, generation, native));
        }
        if matches!(request, UiRequest::Click { .. }) {
            view.update(cx, |view, _| view.clear_development_focus());
        }
    }
    execute(request, generation, viewport, window, cx)
}

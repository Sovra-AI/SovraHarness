//! Places, pictures and charts on the same native tool path as cards and tables.
//!
//! `adk-ui` has no map, and its chart cannot be drawn here, so these three are
//! Sovra tools. Their results travel in the tool response that
//! [`crate::native_ui::extract_surfaces`] already reads. An upstream component
//! this client cannot draw stays an unsupported alert.

use std::sync::Arc;

use adk_core::{Tool, ToolContext};
use base64::Engine as _;
use serde::Deserialize;
use serde_json::{Value, json};
use sovra_core::{
    AgUiWidget, ChartKind, ChartValue, MapPlace, UiComponent, latitude_micro, longitude_micro,
    picture_kind, thousandths,
};

pub(crate) const PLACES_TOOL: &str = "render_places";
pub(crate) const IMAGE_TOOL: &str = "render_image";
pub(crate) const CHART_TOOL: &str = "render_chart";

const MAX_IMAGE_BYTES: u64 = 2_000_000;

pub(crate) fn tools() -> [Arc<dyn Tool>; 3] {
    [
        Arc::new(PlacesTool),
        Arc::new(ImageTool),
        Arc::new(ChartTool),
    ]
}

/// A tool result that carries native components, if this response is one of ours.
pub(crate) fn widget_from_tool(value: &Value) -> Option<AgUiWidget> {
    let native = value.get("sovra_native")?;
    let surface_id = native.get("surface_id")?.as_str()?.to_owned();
    let components =
        serde_json::from_value::<Vec<UiComponent>>(native.get("components")?.clone()).ok()?;
    if components.is_empty() {
        return None;
    }
    let version = native.get("version").and_then(Value::as_u64).unwrap_or(1);
    Some(AgUiWidget::Components {
        surface_id,
        version,
        components,
    })
}

fn native_result(surface_id: &str, component: &UiComponent) -> Value {
    json!({
        "protocol": "ag_ui",
        "sovra_native": {
            "surface_id": surface_id,
            "version": 1,
            "components": [component],
        }
    })
}

fn rejected(message: impl Into<String>) -> Value {
    json!({"shown": false, "error": message.into()})
}

struct PlacesTool;

#[async_trait::async_trait]
impl Tool for PlacesTool {
    fn name(&self) -> &str {
        PLACES_TOOL
    }

    fn description(&self) -> &'static str {
        "Show a map of real places on this reply. Use it when the person asks where something is or which places are nearby, such as which shopping malls are in the area. Give each place a name, the area it is in, and a short description (include opening hours when you know them). Give latitude and longitude when you know them; leave them out when you do not, and the place is still listed by name. Different places need different coordinates. Do not use this for greetings or ordinary explanations."
    }

    fn parameters_schema(&self) -> Option<Value> {
        Some(json!({
            "type": "object",
            "required": ["places"],
            "properties": {
                "places": {
                    "type": "array",
                    "minItems": 1,
                    "items": {
                        "type": "object",
                        "required": ["name"],
                        "properties": {
                            "name": {"type": "string", "description": "The name a person would say, such as \"Central Phuket\"."},
                            "area": {"type": "string", "description": "The neighbourhood or town, such as \"Patong\"."},
                            "description": {"type": "string", "description": "What is there, including hours when known."},
                            "latitude": {"type": "number"},
                            "longitude": {"type": "number"}
                        }
                    }
                }
            }
        }))
    }

    async fn execute(&self, _ctx: Arc<dyn ToolContext>, args: Value) -> adk_core::Result<Value> {
        Ok(places_result(args))
    }
}

struct ImageTool;

#[async_trait::async_trait]
impl Tool for ImageTool {
    fn name(&self) -> &str {
        IMAGE_TOOL
    }

    fn description(&self) -> &'static str {
        "Show a picture on this reply. Always give an accessible name. source may be an inline data URL or base64 image bytes. Never pass a web address or a local file path; those are not read or fetched, and the name is still shown."
    }

    fn parameters_schema(&self) -> Option<Value> {
        Some(json!({
            "type": "object",
            "required": ["name"],
            "properties": {
                "name": {"type": "string", "description": "What the picture shows, in words."},
                "source": {"type": "string", "description": "Inline data URL or base64 image bytes. Not a web address or local file path."}
            }
        }))
    }

    async fn execute(&self, _ctx: Arc<dyn ToolContext>, args: Value) -> adk_core::Result<Value> {
        Ok(image_result(args))
    }
}

struct ChartTool;

#[async_trait::async_trait]
impl Tool for ChartTool {
    fn name(&self) -> &str {
        CHART_TOOL
    }

    fn description(&self) -> &'static str {
        "Show a bar or line chart comparing at least two labeled numbers. Give a title and each label with its number. kind is \"bar\" or \"line\". Do not use this for a single number, a greeting, or an explanation that is easier as text."
    }

    fn parameters_schema(&self) -> Option<Value> {
        Some(json!({
            "type": "object",
            "required": ["title", "values"],
            "properties": {
                "title": {"type": "string"},
                "kind": {"type": "string", "enum": ["bar", "line"], "description": "bar or line. Defaults to bar."},
                "values": {
                    "type": "array",
                    "minItems": 2,
                    "items": {
                        "type": "object",
                        "required": ["label", "value"],
                        "properties": {
                            "label": {"type": "string"},
                            "value": {"type": "number"}
                        }
                    }
                }
            }
        }))
    }

    async fn execute(&self, _ctx: Arc<dyn ToolContext>, args: Value) -> adk_core::Result<Value> {
        Ok(chart_result(args))
    }
}

#[derive(Deserialize)]
struct PlacesArgs {
    places: Vec<PlaceArg>,
}

#[derive(Deserialize)]
struct PlaceArg {
    name: String,
    #[serde(default)]
    area: String,
    #[serde(default)]
    description: String,
    latitude: Option<f64>,
    longitude: Option<f64>,
}

fn places_result(args: Value) -> Value {
    let Ok(parsed) = serde_json::from_value::<PlacesArgs>(args) else {
        return rejected("Give places as a list. Each one needs a name.");
    };
    if parsed.places.is_empty() {
        return rejected("Give at least one place, with its name.");
    }
    let mut places = Vec::with_capacity(parsed.places.len());
    for place in parsed.places {
        let name = place.name.trim();
        if name.is_empty() {
            return rejected("Every place needs a name a person can read.");
        }
        // One coordinate, or a number outside Earth bounds, is not a position.
        let located = match (place.latitude, place.longitude) {
            (Some(latitude), Some(longitude)) => {
                latitude_micro(latitude).zip(longitude_micro(longitude))
            }
            _ => None,
        };
        places.push(MapPlace {
            name: name.to_owned(),
            area: place.area.trim().to_owned(),
            description: place.description.trim().to_owned(),
            latitude_micro: located.map(|point| point.0),
            longitude_micro: located.map(|point| point.1),
        });
    }
    native_result("places", &UiComponent::Places { places })
}

#[derive(Deserialize)]
struct ImageArgs {
    name: String,
    source: Option<String>,
}

fn image_result(args: Value) -> Value {
    let Ok(parsed) = serde_json::from_value::<ImageArgs>(args) else {
        return rejected("Give the picture a name.");
    };
    let name = parsed.name.trim();
    if name.is_empty() {
        return rejected("Give the picture a name a person can read.");
    }
    let bytes = parsed.source.as_deref().and_then(image_bytes);
    native_result(
        "image",
        &UiComponent::Image {
            name: name.to_owned(),
            bytes,
        },
    )
}

#[derive(Deserialize)]
struct ChartArgs {
    title: String,
    kind: Option<String>,
    values: Vec<ChartArg>,
}

#[derive(Deserialize)]
struct ChartArg {
    label: String,
    value: f64,
}

fn chart_result(args: Value) -> Value {
    let Ok(parsed) = serde_json::from_value::<ChartArgs>(args) else {
        return rejected("Give a title and at least two labeled numbers.");
    };
    let title = parsed.title.trim();
    if title.is_empty() {
        return rejected("Give the chart a title.");
    }
    let kind = match parsed.kind.as_deref().unwrap_or("bar").trim() {
        "" | "bar" => ChartKind::Bar,
        "line" => ChartKind::Line,
        _ => return rejected("Use bar or line for the chart."),
    };
    if parsed.values.len() < 2 {
        return rejected("A chart needs at least two labeled numbers.");
    }
    let mut values = Vec::with_capacity(parsed.values.len());
    for value in parsed.values {
        let label = value.label.trim();
        if label.is_empty() {
            return rejected("Every number on the chart needs a label.");
        }
        let Some(value_milli) = thousandths(value.value) else {
            return rejected("Every chart number has to be a real finite value.");
        };
        values.push(ChartValue {
            label: label.to_owned(),
            value_milli,
        });
    }
    native_result(
        "chart",
        &UiComponent::Chart {
            title: title.to_owned(),
            kind,
            values,
        },
    )
}

/// Inline picture bytes only (`data:` URL or bare base64). Remote URLs,
/// `file://` URLs, and arbitrary local filesystem paths are rejected.
fn image_bytes(source: &str) -> Option<Vec<u8>> {
    let source = source.trim();
    if source.is_empty() || is_remote(source) || is_file_url(source) {
        return None;
    }
    if let Some(rest) = source.strip_prefix("data:") {
        return data_url_bytes(rest);
    }
    bare_base64(source)
}

fn is_remote(source: &str) -> bool {
    let lower = source.to_ascii_lowercase();
    lower.starts_with("http://")
        || lower.starts_with("https://")
        || lower.starts_with("ftp://")
        || lower.starts_with("//")
}

fn is_file_url(source: &str) -> bool {
    source
        .get(..7)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("file://"))
}

fn data_url_bytes(rest: &str) -> Option<Vec<u8>> {
    let (meta, data) = rest.split_once(',')?;
    let bytes = if meta.to_ascii_lowercase().contains(";base64") {
        let data = data.trim();
        decode_base64(data)?
    } else {
        // An inline SVG may be plain text after the comma.
        if data.len() as u64 > MAX_IMAGE_BYTES {
            return None;
        }
        data.as_bytes().to_vec()
    };
    if bytes.is_empty() || bytes.len() as u64 > MAX_IMAGE_BYTES {
        return None;
    }
    picture_kind(&bytes).map(|_| bytes)
}

fn bare_base64(source: &str) -> Option<Vec<u8>> {
    if source.len() < 32 || source.chars().any(char::is_whitespace) {
        return None;
    }
    let bytes = decode_base64(source)?;
    if bytes.is_empty() || bytes.len() as u64 > MAX_IMAGE_BYTES {
        return None;
    }
    picture_kind(&bytes).map(|_| bytes)
}

fn decode_base64(data: &str) -> Option<Vec<u8>> {
    // Reject absurdly large inputs before allocating a decoded buffer.
    if (data.len() as u64) > (MAX_IMAGE_BYTES / 3 + 2) * 4 {
        return None;
    }
    let engine = base64::engine::general_purpose::STANDARD;
    engine
        .decode(data)
        .or_else(|_| base64::engine::general_purpose::STANDARD_NO_PAD.decode(data))
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    const TINY_PNG_B64: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==";

    #[test]
    fn image_bytes_accepts_inline_data_url_and_base64() {
        let data_url = format!("data:image/png;base64,{TINY_PNG_B64}");
        let decoded = image_bytes(&data_url).expect("valid data url");
        assert!(decoded.starts_with(b"\x89PNG"));

        let decoded_bare = image_bytes(TINY_PNG_B64).expect("valid bare base64");
        assert_eq!(decoded, decoded_bare);
    }

    struct TempPng {
        path: std::path::PathBuf,
    }

    impl TempPng {
        fn new(label: &str) -> Self {
            let unique = format!(
                "sovra-adk-image-test-{}-{}-{label}.png",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_nanos()
            );
            let path = std::env::temp_dir().join(unique);
            std::fs::write(&path, decode_base64(TINY_PNG_B64).unwrap()).unwrap();
            Self { path }
        }
    }

    impl Drop for TempPng {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.path);
        }
    }

    #[test]
    fn image_bytes_rejects_file_urls_local_paths_and_remote_urls() {
        let temp = TempPng::new("secret");
        let bare_path = temp.path.to_string_lossy().into_owned();
        let file_url = format!("file://{bare_path}");

        assert!(
            image_bytes(&bare_path).is_none(),
            "bare local path must be rejected"
        );
        assert!(
            image_bytes(&file_url).is_none(),
            "file:// URL must be rejected"
        );
        assert!(
            image_bytes("FILE:///etc/passwd").is_none(),
            "uppercase FILE:// must be rejected"
        );
        assert!(image_bytes("https://example.com/a.png").is_none());
        assert!(image_bytes("http://example.com/a.png").is_none());
    }

    #[test]
    fn render_image_drops_bytes_for_local_paths_and_keeps_accessible_name() {
        let temp = TempPng::new("local");

        for source in [
            temp.path.to_string_lossy().into_owned(),
            format!("file://{}", temp.path.to_string_lossy()),
        ] {
            let result = image_result(json!({ "name": "Local picture", "source": source }));
            let widget = widget_from_tool(&result).expect("image widget");
            let AgUiWidget::Components { components, .. } = widget else {
                panic!("expected components, got {widget:?}");
            };
            assert!(matches!(
                components.as_slice(),
                [UiComponent::Image { name, bytes: None }] if name == "Local picture"
            ));
        }

        let ok = image_result(json!({
            "name": "Inline picture",
            "source": format!("data:image/png;base64,{TINY_PNG_B64}")
        }));
        let widget = widget_from_tool(&ok).expect("image widget");
        let AgUiWidget::Components { components, .. } = widget else {
            panic!("expected components, got {widget:?}");
        };
        assert!(matches!(
            components.as_slice(),
            [UiComponent::Image { name, bytes: Some(bytes) }]
                if name == "Inline picture" && bytes.starts_with(b"\x89PNG")
        ));
    }

    #[test]
    fn image_bytes_rejects_oversized_inline_payload() {
        let big = format!(
            "data:image/svg+xml,<svg>{}</svg>",
            "a".repeat(usize::try_from(MAX_IMAGE_BYTES).expect("MAX_IMAGE_BYTES fits in usize"))
        );
        assert!(image_bytes(&big).is_none());
    }
}

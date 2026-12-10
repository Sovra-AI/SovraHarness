//! ADK-UI's AG-UI surface profile translated into native domain components.

use std::sync::Arc;

use adk_core::{Part, Tool, ToolContext};
use adk_ui::{ACTIVE_SURFACE_STATE_KEY, UiToolset, schema::Component};
use serde_json::Value;
use sovra_core::{AgUiWidget, UiComponent};

pub(crate) const INSTRUCTION: &str = "Native UI tools are optional. Answer normal conversational questions directly in Markdown, including ordinary lists and tables. Use a native UI tool when they ask for a card, AG-UI, or an interactive interface, or when a concrete choice or confirmation benefits from buttons. Do not turn greetings, explanations or simple answers into cards, menus or task workflows. Never invent progress, actions or tool results. When a connected service already showed a native card, do not wrap it again. If run_terminal_command is available, never ask in chat whether you may run a command or change files, and never paste a command in chat for the person to copy or run themselves: call that tool so they see Allow once, Always allow, and Don't allow on a card. Permission is that card, not a chat question. When they click a button, their next message is the button's visible label — treat that as their choice and continue. When they ask where something is, or which places are nearby — for example which shopping malls are in the area — call render_places with each place's name, area, short description (include hours when you know them) and coordinates when you know them. Different places need different coordinates. A place you cannot locate still needs its name, area and description. Call render_image for a picture and always give its accessible name; pass only an inline data URL, base64 bytes, or a local file, never a web address. Call render_chart when comparing two or more numbers: give a title and each label with its number, using bar or line. Ordinary greetings and explanations stay Markdown. Use only tools actually available in this session.";

// Advertise only tools whose entire output can be rendered by this native client,
// plus Sovra's own computer-pool card, which travels with them.
pub(crate) fn tools() -> Vec<Arc<dyn Tool>> {
    UiToolset::all_tools()
        .into_iter()
        .filter(|tool| {
            matches!(
                tool.name(),
                "render_card"
                    | "render_alert"
                    | "render_confirm"
                    | "render_table"
                    | "render_progress"
            )
        })
        .map(|tool| Arc::new(NativeTool(tool)) as Arc<dyn Tool>)
        .chain(crate::native_components::tools())
        .chain(std::iter::once(crate::pool_cards::tool()))
        .collect()
}

struct NativeTool(Arc<dyn Tool>);

#[async_trait::async_trait]
impl Tool for NativeTool {
    fn name(&self) -> &str {
        self.0.name()
    }
    fn description(&self) -> &str {
        self.0.description()
    }
    fn parameters_schema(&self) -> Option<Value> {
        self.0.parameters_schema()
    }
    async fn execute(&self, ctx: Arc<dyn ToolContext>, mut args: Value) -> adk_core::Result<Value> {
        // Transport is a host decision, not something the model should guess.
        if let Some(args) = args.as_object_mut() {
            args.insert("protocol".into(), Value::String("ag_ui".into()));
            args.insert(
                "ag_ui_thread_id".into(),
                Value::String(ctx.session_id().into()),
            );
        }
        self.0.execute(ctx, args).await
    }
}

pub(crate) fn extract_surfaces(event: &adk_core::Event) -> Vec<AgUiWidget> {
    let Some(content) = &event.llm_response.content else {
        return Vec::new();
    };
    content
        .parts
        .iter()
        .filter_map(|part| {
            let Part::FunctionResponse {
                function_response, ..
            } = part
            else {
                return None;
            };
            let revision = event.actions.state_delta.get(ACTIVE_SURFACE_STATE_KEY);
            decode_surface(&function_response.response, revision)
                .or_else(|| crate::native_components::widget_from_tool(&function_response.response))
        })
        .collect()
}

fn decode_surface(value: &Value, revision: Option<&Value>) -> Option<AgUiWidget> {
    if value.get("protocol")?.as_str()? != "ag_ui" {
        return None;
    }
    let events = value.pointer("/events")?.as_array()?;
    // ADK emits both ACTIVITY_SNAPSHOT and CUSTOM for the same surface. Consume
    // CUSTOM once, avoiding duplicate cards from the compatibility event pair.
    for event in events {
        if event.get("type").and_then(Value::as_str) != Some("CUSTOM")
            || event.get("name").and_then(Value::as_str) != Some("adk.ui.surface")
        {
            continue;
        }
        let surface = event.pointer("/value/surface")?;
        let surface_id = surface.get("surfaceId")?.as_str()?.to_owned();
        let response: adk_ui::schema::UiResponse =
            serde_json::from_value(surface.pointer("/dataModel/adk_ui_response")?.clone()).ok()?;
        let version = revision
            .filter(|r| r.get("id").and_then(Value::as_str) == Some(&surface_id))
            .and_then(|r| r.get("version"))
            .and_then(Value::as_u64)
            .unwrap_or(1);
        return Some(AgUiWidget::Components {
            surface_id,
            version,
            components: response.components.into_iter().map(convert).collect(),
        });
    }
    None
}

fn convert(component: Component) -> UiComponent {
    match component {
        Component::Text(text) => UiComponent::Text {
            text: text.content,
            heading: matches!(
                text.variant,
                adk_ui::schema::TextVariant::H1
                    | adk_ui::schema::TextVariant::H2
                    | adk_ui::schema::TextVariant::H3
                    | adk_ui::schema::TextVariant::H4
            ),
        },
        Component::Card(card) => UiComponent::Card {
            title: card.title.unwrap_or_default(),
            description: card.description.unwrap_or_default(),
            children: card
                .content
                .into_iter()
                .chain(card.footer.unwrap_or_default())
                .map(convert)
                .collect(),
        },
        Component::Stack(stack) => {
            let children = stack.children.into_iter().map(convert).collect();
            match stack.direction {
                adk_ui::schema::StackDirection::Horizontal => UiComponent::Row(children),
                adk_ui::schema::StackDirection::Vertical => UiComponent::Column(children),
            }
        }
        Component::Container(container) => {
            UiComponent::Column(container.children.into_iter().map(convert).collect())
        }
        Component::Table(table) => UiComponent::Table {
            rows: table
                .data
                .iter()
                .map(|row| {
                    table
                        .columns
                        .iter()
                        .map(|column| {
                            row.get(&column.accessor_key).map_or_else(String::new, |v| {
                                v.as_str().map_or_else(|| v.to_string(), str::to_owned)
                            })
                        })
                        .collect()
                })
                .collect(),
            headers: table.columns.into_iter().map(|c| c.header).collect(),
        },
        Component::List(list) => UiComponent::Column(
            list.items
                .into_iter()
                .enumerate()
                .map(|(i, text)| UiComponent::Text {
                    text: if list.ordered {
                        format!("{}. {text}", i + 1)
                    } else {
                        format!("• {text}")
                    },
                    heading: false,
                })
                .collect(),
        ),
        Component::KeyValue(values) => UiComponent::Table {
            headers: vec!["Name".into(), "Value".into()],
            rows: values
                .pairs
                .into_iter()
                .map(|pair| vec![pair.key, pair.value])
                .collect(),
        },
        Component::CodeBlock(code) => UiComponent::Code(code.code),
        Component::Badge(badge) => UiComponent::Badge(badge.label),
        Component::Alert(alert) => UiComponent::Alert {
            title: alert.title,
            description: alert.description.unwrap_or_default(),
        },
        Component::Progress(progress) => UiComponent::Progress {
            label: progress.label.unwrap_or_default(),
            value: progress.value.min(100),
        },
        Component::Button(button) => UiComponent::Button {
            label: button.label,
            action_id: button.action_id,
            disabled: button.disabled,
        },
        Component::Divider(_) => UiComponent::Divider,
        // These components cannot be emitted by the advertised tools. Be explicit
        // if a future tool adds them instead of silently dropping user content.
        other => UiComponent::Alert {
            title: "Unsupported component".into(),
            description: format!(
                "This component needs a native renderer: {}",
                serde_json::to_value(other)
                    .ok()
                    .and_then(|v| v.get("type").and_then(Value::as_str).map(str::to_owned))
                    .unwrap_or_default()
            ),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use adk_ui::interop::{UiSurface, surface_to_event_stream};
    use serde_json::json;

    #[test]
    fn decodes_actual_agui_stream_without_duplicate_compatibility_surface() {
        let surface = UiSurface::new("summary", "default", vec![]).with_data_model(Some(json!({
            "adk_ui_response": {"components": [
                {"type":"card", "title":"Report", "content":[
                    {"type":"text", "content":"Complete"},
                    {"type":"button", "label":"Continue", "action_id":"next"}
                ]},
                {"type":"table", "columns":[{"header":"Name", "accessor_key":"name"}], "data":[{"name":"Sovra"}]}
            ]}
        })));
        let payload =
            json!({"protocol":"ag_ui", "events":surface_to_event_stream(&surface,"thread","run")});
        let widget = decode_surface(&payload, Some(&json!({"id":"summary","version":2})))
            .expect("valid upstream surface");
        let AgUiWidget::Components {
            surface_id,
            version,
            components,
        } = widget
        else {
            panic!("components expected")
        };
        assert_eq!(surface_id, "summary");
        assert_eq!(version, 2);
        assert_eq!(components.len(), 2);
        assert!(
            matches!(&components[0], UiComponent::Card { children, .. } if children.len() == 2)
        );
        assert!(
            matches!(&components[1], UiComponent::Table { rows, .. } if rows == &vec![vec!["Sovra".to_owned()]])
        );
        assert!(decode_surface(&json!({"protocol":"ag_ui","events":[]}), None).is_none());
    }

    #[test]
    fn button_replies_are_the_visible_label_not_json() {
        assert!(!INSTRUCTION.contains("surface_ref"), "{INSTRUCTION}");
        assert!(!INSTRUCTION.contains("button_click"), "{INSTRUCTION}");
        assert!(INSTRUCTION.contains("visible label"), "{INSTRUCTION}");
        assert!(INSTRUCTION.contains("AG-UI"), "{INSTRUCTION}");
        assert!(
            INSTRUCTION.contains("run_terminal_command"),
            "{INSTRUCTION}"
        );
        assert!(INSTRUCTION.contains("Always allow"), "{INSTRUCTION}");
        assert!(
            INSTRUCTION.contains("paste a command in chat for the person to copy or run"),
            "{INSTRUCTION}"
        );
    }

    #[test]
    fn places_image_and_chart_come_from_the_native_tools() {
        let offered = tools();
        let names: Vec<String> = offered.iter().map(|tool| tool.name().to_owned()).collect();
        println!("native tools: {}", names.join(", "));
        for name in [
            "render_card",
            "render_alert",
            "render_confirm",
            "render_table",
            "render_progress",
            "render_places",
            "render_image",
            "render_chart",
        ] {
            assert!(
                names.iter().any(|offered| offered == name),
                "missing {name} in {names:?}"
            );
        }
        assert!(INSTRUCTION.contains("shopping malls"), "{INSTRUCTION}");
        assert!(INSTRUCTION.contains("render_places"), "{INSTRUCTION}");
        assert!(INSTRUCTION.contains("render_image"), "{INSTRUCTION}");
        assert!(INSTRUCTION.contains("render_chart"), "{INSTRUCTION}");
        assert!(
            INSTRUCTION.contains("Ordinary greetings and explanations stay Markdown"),
            "{INSTRUCTION}"
        );
        println!("model instruction: {INSTRUCTION}");

        let places = run_tool(
            "render_places",
            json!({
                "places": [
                    {
                        "name": "Central Phuket",
                        "area": "Phuket Town",
                        "description": "Floresta and Festival, joined by a skywalk. Open 11:00–22:00.",
                        "latitude": 7.875,
                        "longitude": 98.375
                    },
                    {
                        "name": "Jungceylon",
                        "area": "Patong",
                        "description": "In Patong, with a food court and an evening square. Open 11:00–22:00.",
                        "latitude": 7.75,
                        "longitude": 98.25
                    }
                ]
            }),
        );
        let component = first_component("render_places", &places);
        let UiComponent::Places { places: malls } = &component else {
            panic!("places tool must return a map, got {component:?}");
        };
        assert_eq!(malls.len(), 2);
        assert_eq!(malls[0].name, "Central Phuket");
        assert_eq!(malls[0].area, "Phuket Town");
        assert!(malls[0].description.contains("11:00"));
        assert_eq!(malls[0].latitude_micro, Some(7_875_000));
        assert_eq!(malls[0].longitude_micro, Some(98_375_000));
        assert_eq!(malls[1].name, "Jungceylon");
        assert_eq!(malls[1].area, "Patong");
        assert!(malls[1].description.contains("evening square"));
        assert_eq!(malls[1].latitude_micro, Some(7_750_000));
        assert_eq!(malls[1].longitude_micro, Some(98_250_000));
        assert_ne!(malls[0].latitude_micro, malls[1].latitude_micro);
        assert_ne!(malls[0].longitude_micro, malls[1].longitude_micro);
        println!(
            "places name={} area={} description={} latitude_micro={:?} longitude_micro={:?}",
            malls[0].name,
            malls[0].area,
            malls[0].description,
            malls[0].latitude_micro,
            malls[0].longitude_micro
        );
        println!(
            "places name={} area={} description={} latitude_micro={:?} longitude_micro={:?}",
            malls[1].name,
            malls[1].area,
            malls[1].description,
            malls[1].latitude_micro,
            malls[1].longitude_micro
        );
        let saved = serde_json::to_string(&component).expect("map saves");
        assert_eq!(
            serde_json::from_str::<UiComponent>(&saved).expect("map loads"),
            component
        );
        println!("places tool returned both malls with distinct coordinates");

        let png = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==";
        let image = run_tool(
            "render_image",
            json!({
                "name": "Central Phuket mall",
                "source": format!("data:image/png;base64,{png}")
            }),
        );
        let picture = first_component("render_image", &image);
        let UiComponent::Image { name, bytes } = &picture else {
            panic!("image tool must return a picture, got {picture:?}");
        };
        assert_eq!(name, "Central Phuket mall");
        assert!(
            bytes
                .as_ref()
                .is_some_and(|bytes| bytes.starts_with(b"\x89PNG"))
        );
        let png_bytes = bytes.as_ref().map_or(0, Vec::len);
        println!("image name={name:?} png_bytes={png_bytes}");
        let remote = run_tool(
            "render_image",
            json!({"name": "Central Phuket mall", "source": "https://example.com/mall.png"}),
        );
        let named = first_component("render_image", &remote);
        assert!(matches!(
            named,
            UiComponent::Image { name, bytes: None } if name == "Central Phuket mall"
        ));
        println!("image tool kept the accessible name for a web address");

        let chart = run_tool(
            "render_chart",
            json!({
                "title": "Shops compared",
                "kind": "bar",
                "values": [
                    {"label": "Floresta", "value": 120},
                    {"label": "Festival", "value": 80}
                ]
            }),
        );
        let compared = first_component("render_chart", &chart);
        let UiComponent::Chart {
            title,
            kind,
            values,
        } = &compared
        else {
            panic!("chart tool must return a chart, got {compared:?}");
        };
        assert_eq!(title, "Shops compared");
        assert_eq!(*kind, sovra_core::ChartKind::Bar);
        assert_eq!(values[0].label, "Floresta");
        assert_eq!(values[0].value_milli, 120_000);
        assert_eq!(values[1].label, "Festival");
        assert_eq!(values[1].value_milli, 80_000);
        println!(
            "chart title={title:?} kind={kind:?} {}={} {}={}",
            values[0].label, values[0].value_milli, values[1].label, values[1].value_milli
        );
        let line = run_tool(
            "render_chart",
            json!({
                "title": "Hours",
                "kind": "line",
                "values": [
                    {"label": "Opens", "value": 11},
                    {"label": "Closes", "value": 22}
                ]
            }),
        );
        assert!(matches!(
            first_component("render_chart", &line),
            UiComponent::Chart {
                kind: sovra_core::ChartKind::Line,
                ..
            }
        ));
        let rejected = run_tool(
            "render_chart",
            json!({
                "title": "Shares",
                "kind": "pie",
                "values": [
                    {"label": "A", "value": 1},
                    {"label": "B", "value": 2}
                ]
            }),
        );
        assert_eq!(rejected["shown"], false);
        assert_eq!(extract_from_response("render_chart", &rejected).len(), 0);
        println!("chart tool returned the labeled comparison");

        let upstream_chart: Component = serde_json::from_str(
            r#"{"type":"chart","kind":"bar","x_key":"name","y_keys":["value"],"data":[{"name":"A","value":1}]}"#,
        )
        .expect("upstream chart json");
        let upstream_image: Component = serde_json::from_str(
            r#"{"type":"image","src":"https://example.com/a.png","alt":"Mall"}"#,
        )
        .expect("upstream image json");
        for component in [upstream_chart, upstream_image] {
            let alert = convert(component);
            assert!(
                matches!(alert, UiComponent::Alert { ref title, .. } if title == "Unsupported component"),
                "upstream chart and image stay unsupported, got {alert:?}"
            );
        }
        println!("native tools test passed");
    }

    fn run_tool(name: &str, args: Value) -> Value {
        let tool = tools()
            .into_iter()
            .find(|tool| tool.name() == name)
            .unwrap_or_else(|| panic!("shipped tool {name}"));
        futures::executor::block_on(tool.execute(Arc::new(FakeToolContext::new()), args))
            .unwrap_or_else(|error| panic!("{name} failed: {error}"))
    }

    fn first_component(name: &str, response: &Value) -> UiComponent {
        let widgets = extract_from_response(name, response);
        let Some(AgUiWidget::Components { components, .. }) = widgets.into_iter().next() else {
            panic!("{name} did not become a native surface: {response}");
        };
        components
            .into_iter()
            .next()
            .unwrap_or_else(|| panic!("{name} was empty"))
    }

    fn extract_from_response(name: &str, response: &Value) -> Vec<AgUiWidget> {
        let mut event = adk_core::Event::new("invocation");
        let mut content = adk_core::Content::new("tool");
        content.parts.push(Part::FunctionResponse {
            function_response: adk_core::FunctionResponseData::new(name, response.clone()),
            id: None,
            annotations: None,
        });
        event.llm_response.content = Some(content);
        extract_surfaces(&event)
    }

    struct FakeToolContext {
        content: adk_core::Content,
        actions: std::sync::Mutex<adk_core::EventActions>,
    }

    impl FakeToolContext {
        fn new() -> Self {
            Self {
                content: adk_core::Content::new("user"),
                actions: std::sync::Mutex::new(adk_core::EventActions::default()),
            }
        }
    }

    #[async_trait::async_trait]
    impl adk_core::ReadonlyContext for FakeToolContext {
        fn invocation_id(&self) -> &'static str {
            "invocation"
        }
        fn agent_name(&self) -> &'static str {
            "sovra"
        }
        fn user_id(&self) -> &'static str {
            "user"
        }
        fn app_name(&self) -> &'static str {
            "sovra"
        }
        fn session_id(&self) -> &'static str {
            "session"
        }
        fn branch(&self) -> &'static str {
            ""
        }
        fn user_content(&self) -> &adk_core::Content {
            &self.content
        }
    }

    #[async_trait::async_trait]
    impl adk_core::CallbackContext for FakeToolContext {
        fn artifacts(&self) -> Option<Arc<dyn adk_core::Artifacts>> {
            None
        }
    }

    #[async_trait::async_trait]
    impl ToolContext for FakeToolContext {
        fn function_call_id(&self) -> &'static str {
            "call"
        }
        fn actions(&self) -> adk_core::EventActions {
            self.actions.lock().expect("test lock").clone()
        }
        fn set_actions(&self, actions: adk_core::EventActions) {
            *self.actions.lock().expect("test lock") = actions;
        }
        async fn search_memory(
            &self,
            _query: &str,
        ) -> adk_core::Result<Vec<adk_core::MemoryEntry>> {
            Ok(Vec::new())
        }
    }
}

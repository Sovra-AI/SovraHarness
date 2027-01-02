//! Render ADK-UI components as native GPUI controls, using Sovra theme roles.

use crate::{
    design::{self, SovraStyled as _, Surface, TextRole},
    shell::Shell,
};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Sizable as _, chart::BarChart, chart::LineChart, h_flex,
    progress::Progress, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, Context, Image, ImageFormat, InteractiveElement as _, IntoElement, MouseButton,
    ObjectFit, ParentElement as _, ScrollDelta, SharedString, StatefulInteractiveElement as _,
    Styled as _, StyledImage as _, TestSupportExt as _, canvas, div, img, relative,
};
use sovra_core::{ChartKind, ChartValue, MapPlace, PictureKind, UiComponent};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use crate::map_view::{MAP_BITMAP_HEIGHT, MAP_BITMAP_WIDTH, MapState, TilesStatus};

pub(crate) fn render_surface(
    components: &[UiComponent],
    index: usize,
    maps: &Rc<RefCell<MapState>>,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let t = design::tokens(cx);
    v_flex()
        .id(("native-surface", index))
        .test_support()
        .w_full()
        .min_w_0()
        .gap(t.space.small)
        .children(
            components.iter().enumerate().map(|(i, component)| {
                render_component(component, &format!("{index}-{i}"), maps, cx)
            }),
        )
        .into_any_element()
}

fn render_component(
    component: &UiComponent,
    path: &str,
    maps: &Rc<RefCell<MapState>>,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let t = design::tokens(cx);
    let children = |items: &[UiComponent], cx: &mut Context<Shell>| -> Vec<AnyElement> {
        items
            .iter()
            .enumerate()
            .map(|(i, item)| render_component(item, &format!("{path}-{i}"), maps, cx))
            .collect()
    };
    match component {
        UiComponent::Text {
            text,
            heading: true,
        } => div()
            .sovra_text(TextRole::SectionTitle, cx)
            .child(text.clone())
            .into_any_element(),
        UiComponent::Text {
            text,
            heading: false,
        } => div()
            .sovra_text(TextRole::Body, cx)
            .child(crate::agui_widgets::agent_markdown(
                SharedString::from(format!("native-text-{path}")),
                text,
            ))
            .into_any_element(),
        UiComponent::Card {
            title,
            description,
            children: items,
        } => v_flex()
            .sovra_surface(Surface::Matte, cx)
            .p(t.space.medium)
            .gap(t.space.small)
            .child(
                div()
                    .sovra_text(TextRole::SectionTitle, cx)
                    .child(title.clone()),
            )
            .children((!description.is_empty()).then(|| {
                div()
                    .text_color(t.text_secondary)
                    .child(crate::agui_widgets::agent_markdown(
                        SharedString::from(format!("native-card-description-{path}")),
                        description,
                    ))
            }))
            .children(children(items, cx))
            .into_any_element(),
        UiComponent::Row(items) => h_flex()
            .flex_wrap()
            .gap(t.space.small)
            .children(children(items, cx))
            .into_any_element(),
        UiComponent::Column(items) => v_flex()
            .gap(t.space.small)
            .children(children(items, cx))
            .into_any_element(),
        UiComponent::Table { headers, rows } => {
            let row = |cells: &[String], header: bool| {
                h_flex()
                    .w_full()
                    .gap(t.space.small)
                    .p(t.space.compact)
                    .sovra_surface(
                        if header {
                            Surface::Matte
                        } else {
                            Surface::Subtle
                        },
                        cx,
                    )
                    .children(cells.iter().map(|cell| {
                        div()
                            .flex_1()
                            .min_w_0()
                            .sovra_text(
                                if header {
                                    TextRole::Caption
                                } else {
                                    TextRole::Body
                                },
                                cx,
                            )
                            .child(cell.clone())
                    }))
            };
            v_flex()
                .w_full()
                .gap(t.space.compact)
                .child(row(headers, true))
                .children(rows.iter().map(|cells| row(cells, false)))
                .into_any_element()
        }
        UiComponent::Code(code) => div()
            .w_full()
            .p(t.space.small)
            .bg(t.code_background)
            .font_family(cx.theme().mono_font_family.clone())
            .child(code.clone())
            .into_any_element(),
        UiComponent::Badge(text) => div()
            .px(t.space.small)
            .py(t.space.compact)
            .rounded(t.radius.pill)
            .sovra_surface(Surface::Subtle, cx)
            .sovra_text(TextRole::Caption, cx)
            .child(text.clone())
            .into_any_element(),
        UiComponent::Alert { title, description } => v_flex()
            .p(t.space.medium)
            .gap(t.space.compact)
            .sovra_surface(Surface::Subtle, cx)
            .child(
                div()
                    .sovra_text(TextRole::SectionTitle, cx)
                    .child(title.clone()),
            )
            .child(description.clone())
            .into_any_element(),
        UiComponent::Progress { label, value } => v_flex()
            .gap(t.space.compact)
            .child(format!("{label} · {value}%"))
            .child(
                Progress::new(SharedString::from(format!("surface-progress-{path}")))
                    .accessibility_label(label.clone())
                    .value(f32::from(*value)),
            )
            .into_any_element(),
        UiComponent::Button {
            label,
            action_id,
            disabled,
        } => {
            if let Some(setup_target) = action_id.strip_prefix("setup:") {
                let target = setup_target.to_owned();
                let button_id = SharedString::from(format!("surface-setup-{target}"));
                let button = if matches!(
                    target.as_str(),
                    "openrouter-key" | "selected-key" | "recommended-models"
                ) {
                    design::primary_button(button_id, label.clone(), cx)
                } else {
                    design::button(button_id, label.clone(), cx)
                };
                return button
                    .disabled(*disabled)
                    .on_click(cx.listener(move |shell, _, window, cx| {
                        shell.handle_llm_setup_action(&target, window, cx);
                    }))
                    .map(design::in_sight)
                    .into_any_element();
            }
            // What is sent as the person's message is exactly what the button
            // shows: a blank label must never send hidden words in their name.
            let shown = if label.trim().is_empty() {
                action_id.clone()
            } else {
                label.clone()
            };
            let prompt = shown.clone();
            design::button(
                SharedString::from(format!("surface-action-{path}")),
                shown,
                cx,
            )
            .disabled(*disabled)
            .on_click(cx.listener(move |shell, _, window, cx| {
                shell.send_prompt_text(&prompt, window, cx);
            }))
            .map(design::in_sight)
            .into_any_element()
        }
        UiComponent::Divider => div()
            .w_full()
            .border_b_1()
            .border_color(cx.theme().border)
            .into_any_element(),
        UiComponent::Places { places } => render_places(places, path, maps, cx),
        UiComponent::Image { name, bytes } => render_image(name, bytes.as_deref(), path, cx),
        UiComponent::Chart {
            title,
            kind,
            values,
        } => render_chart(title, *kind, values, path, cx),
    }
}

/// An interactive OpenStreetMap view of located places, followed by a card for
/// every place by name (including unlocated ones). Choosing a place name sends
/// only the name a person can read.
fn render_places(
    places: &[MapPlace],
    path: &str,
    maps: &Rc<RefCell<MapState>>,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let t = design::tokens(cx);
    let dark = cx.theme().is_dark();
    let (camera, is_default_view, is_dragging, selected_pin) = {
        let state = maps.borrow();
        (
            state.camera(path),
            state.is_default_view(path),
            state.is_dragging(path),
            state.selected_pin(path),
        )
    };
    let viewport = sovra_core::map::compute_viewport_with_camera(
        places,
        MAP_BITMAP_WIDTH,
        MAP_BITMAP_HEIGHT,
        camera,
    );

    // Assign sequential pin numbers (1, 2, ...) to located places so map markers
    // and list cards match 1:1.
    let mut pin_numbers: Vec<Option<usize>> = Vec::with_capacity(places.len());
    let mut next_pin = 1usize;
    for place in places {
        if place.coordinates().is_some() {
            pin_numbers.push(Some(next_pin));
            next_pin += 1;
        } else {
            pin_numbers.push(None);
        }
    }

    let map_section = viewport.map(|viewport| {
        let (pending_fetch, grid_backdrop, tile_layers, tiles_status) = {
            let mut state = maps.borrow_mut();
            state.record_viewport(path, &viewport);
            let pending = state.request_missing_tiles(&viewport);
            let grid = state.grid_image(dark);
            let status = state.status(&viewport);
            let tile_w = sovra_core::map::ViewportTile::width_ratio(viewport.width_px);
            let tile_h = sovra_core::map::ViewportTile::height_ratio(viewport.height_px);
            let mut layers = Vec::with_capacity(viewport.tiles.len());
            for placed in &viewport.tiles {
                if let Some(tile_img) = state.tile_image(placed.coord, dark) {
                    layers.push((
                        placed.left_ratio(viewport.width_px),
                        placed.top_ratio(viewport.height_px),
                        tile_w,
                        tile_h,
                        tile_img,
                    ));
                }
            }
            (pending, grid, layers, status)
        };
        if let Some(cmd) = pending_fetch {
            let _ = cx.global::<crate::RuntimeClient>().0.send(cmd);
        }

        let tile_elements = tile_layers
            .into_iter()
            .map(|(left, top, width, height, tile_img)| {
                img(tile_img)
                    .absolute()
                    .left(relative(left))
                    .top(relative(top))
                    .w(relative(width))
                    .h(relative(height))
                    .object_fit(ObjectFit::Fill)
            });

        let bounds_path = path.to_owned();
        let weak = cx.weak_entity();
        let bounds_sensor = canvas(
            move |bounds, _, cx| {
                let _ = weak.update(cx, |shell, _| {
                    shell
                        .chat
                        .maps
                        .borrow_mut()
                        .set_bounds(&bounds_path, bounds);
                });
            },
            |_, (), _, _| {},
        )
        .absolute()
        .inset_0();

        let mut markers = Vec::new();
        for pin in &viewport.pins {
            if !pin.in_view {
                continue;
            }
            let Some(place) = places.get(pin.index) else {
                continue;
            };
            let number = pin_numbers
                .get(pin.index)
                .copied()
                .flatten()
                .unwrap_or(pin.index + 1);
            let is_selected = selected_pin == Some(pin.index);
            let pin_bg = if is_selected {
                t.map.pin_selected_bg
            } else {
                t.map.pin_bg
            };
            let pin_fg = if is_selected {
                t.map.pin_selected_fg
            } else {
                t.map.pin_fg
            };
            let pin_path = path.to_owned();
            let pin_index = pin.index;
            let name = place.name.clone();
            markers.push(
                div()
                    .id(SharedString::from(format!(
                        "place-marker-{path}-{}",
                        pin.index
                    )))
                    .test_support()
                    .aria_label(name)
                    .cursor_pointer()
                    .absolute()
                    .left(relative(pin.x_ratio))
                    .top(relative(pin.y_ratio))
                    .ml(-t.map.pin_half)
                    .mt(-t.map.pin_half)
                    .w(t.map.pin_size)
                    .h(t.map.pin_size)
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(t.radius.pill)
                    .bg(pin_bg)
                    .text_color(pin_fg)
                    .border_2()
                    .border_color(t.map.pin_ring)
                    .sovra_text(TextRole::Caption, cx)
                    .child(number.to_string())
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |shell, _, _, cx| {
                        shell
                            .chat
                            .maps
                            .borrow_mut()
                            .toggle_pin(&pin_path, pin_index);
                        cx.notify();
                    })),
            );
        }

        let zoom_in_path = path.to_owned();
        let zoom_out_path = path.to_owned();
        let zoom_reset_path = path.to_owned();
        let mut controls = h_flex()
            .absolute()
            .top(t.space.small)
            .right(t.space.small)
            .gap(t.space.compact)
            .items_center()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                design::floating_button(
                    SharedString::from(format!("place-zoom-in-{path}")),
                    "+",
                    cx,
                )
                .small()
                .accessibility_label("Zoom in")
                .on_click(cx.listener(move |shell, _, _, cx| {
                    if shell
                        .chat
                        .maps
                        .borrow_mut()
                        .zoom_at_point(&zoom_in_path, 1, None)
                    {
                        cx.notify();
                    }
                })),
            )
            .child(
                design::floating_button(
                    SharedString::from(format!("place-zoom-out-{path}")),
                    "−",
                    cx,
                )
                .small()
                .accessibility_label("Zoom out")
                .on_click(cx.listener(move |shell, _, _, cx| {
                    if shell
                        .chat
                        .maps
                        .borrow_mut()
                        .zoom_at_point(&zoom_out_path, -1, None)
                    {
                        cx.notify();
                    }
                })),
            );
        if !is_default_view {
            controls = controls.child(
                design::floating_button(
                    SharedString::from(format!("place-zoom-reset-{path}")),
                    "Fit",
                    cx,
                )
                .small()
                .accessibility_label("Reset map view")
                .on_click(cx.listener(move |shell, _, _, cx| {
                    shell.chat.maps.borrow_mut().reset_camera(&zoom_reset_path);
                    cx.notify();
                })),
            );
        }

        let status_note = match tiles_status {
            TilesStatus::Ready => None,
            TilesStatus::Loading => Some("Loading map…"),
            TilesStatus::Unavailable => Some("Map tiles unavailable offline"),
        };

        let drag_start_path = path.to_owned();
        let drag_move_path = path.to_owned();
        let drag_up_path = path.to_owned();
        let drag_out_path = path.to_owned();
        let scroll_path = path.to_owned();
        let pinch_path = path.to_owned();

        let mut map_box = div()
            .id(SharedString::from(format!("place-map-{path}")))
            .test_support()
            .aria_label("Map of places. Drag to pan and scroll to zoom.")
            .relative()
            .overflow_hidden()
            .w(t.map.width)
            .h(t.map.height)
            .max_w_full()
            .rounded(t.radius.card)
            .border_1()
            .border_color(cx.theme().border)
            .bg(t.graph.backdrop);
        map_box = if is_dragging {
            map_box.cursor_grabbing()
        } else {
            map_box.cursor_grab()
        };
        let mut map_box = map_box
            .child(
                img(grid_backdrop)
                    .w_full()
                    .h_full()
                    .object_fit(ObjectFit::Fill),
            )
            .children(tile_elements)
            .child(bounds_sensor)
            .children(markers)
            .child(controls)
            .child(
                div()
                    .id(SharedString::from(format!("place-attribution-{path}")))
                    .test_support()
                    .aria_label("OpenStreetMap copyright")
                    .cursor_pointer()
                    .absolute()
                    .bottom(t.space.compact)
                    .right(t.space.compact)
                    .px(t.space.compact)
                    .py(t.space.hair)
                    .rounded(t.radius.small)
                    .bg(t.map.overlay_bg)
                    .text_color(t.map.overlay_fg)
                    .sovra_text(TextRole::Caption, cx)
                    .child("© OpenStreetMap contributors")
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(|_, _, cx| cx.open_url(sovra_core::map::OSM_COPYRIGHT_URL)),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |shell, event: &gpui_kit::MouseDownEvent, _, cx| {
                    let mut state = shell.chat.maps.borrow_mut();
                    if event.click_count >= 2 {
                        if state.zoom_at_point(&drag_start_path, 1, Some(event.position)) {
                            cx.notify();
                        }
                    } else {
                        state.start_drag(&drag_start_path, event.position);
                        cx.notify();
                    }
                }),
            )
            .on_mouse_move(
                cx.listener(move |shell, event: &gpui_kit::MouseMoveEvent, _, cx| {
                    let mut state = shell.chat.maps.borrow_mut();
                    if event.pressed_button == Some(MouseButton::Left) {
                        if state.update_drag(&drag_move_path, event.position) {
                            cx.notify();
                        }
                    } else if state.end_drag(&drag_move_path) {
                        cx.notify();
                    }
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(move |shell, _, _, cx| {
                    if shell.chat.maps.borrow_mut().end_drag(&drag_up_path) {
                        cx.notify();
                    }
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(move |shell, _, _, cx| {
                    if shell.chat.maps.borrow_mut().end_drag(&drag_out_path) {
                        cx.notify();
                    }
                }),
            )
            .on_scroll(
                cx.listener(move |shell, event: &gpui_kit::ScrollEvent, window, cx| {
                    let (lines, discrete) = match event.delta {
                        ScrollDelta::Pixels(delta) => (delta.y / window.line_height(), false),
                        ScrollDelta::Lines(delta) => (delta.y, true),
                    };
                    if shell.chat.maps.borrow_mut().apply_scroll_lines(
                        &scroll_path,
                        lines,
                        discrete,
                        event.position,
                    ) {
                        cx.notify();
                    }
                    cx.stop_propagation();
                }),
            )
            .on_pinch(
                cx.listener(move |shell, event: &gpui_kit::PinchEvent, _, cx| {
                    if shell.chat.maps.borrow_mut().apply_pinch(
                        &pinch_path,
                        event.delta,
                        event.position,
                    ) {
                        cx.notify();
                    }
                    cx.stop_propagation();
                }),
            );

        if let Some(message) = status_note {
            map_box = map_box.child(
                div()
                    .id(SharedString::from(format!("place-map-status-{path}")))
                    .test_support()
                    .aria_label(message)
                    .absolute()
                    .bottom(t.space.compact)
                    .left(t.space.compact)
                    .px(t.space.compact)
                    .py(t.space.hair)
                    .rounded(t.radius.small)
                    .bg(t.map.overlay_bg)
                    .text_color(t.map.overlay_fg)
                    .sovra_text(TextRole::Caption, cx)
                    .child(message),
            );
        }

        let callout = selected_pin
            .and_then(|idx| places.get(idx).map(|place| (idx, place)))
            .map(|(idx, place)| {
                // The AI named the place, and this is sent as the person's message. A name
                // such as `/pay-bills` must neither start a skill nor count as theirs.
                let name: Vec<&str> = place
                    .name
                    .split('/')
                    .map(str::trim)
                    .filter(|part| !part.is_empty())
                    .collect();
                let question = format!("Tell me about {}", name.join(" / "));
                let open_maps_url = place
                    .coordinates()
                    .map(|(lat, lon)| sovra_core::map::osm_place_url(lat, lon, 16));
                let mut actions = h_flex().flex_wrap().gap(t.space.compact).child(
                    design::button(
                        SharedString::from(format!("place-callout-ask-{path}-{idx}")),
                        "Ask about this place",
                        cx,
                    )
                    .small()
                    .on_click(cx.listener(move |shell, _, window, cx| {
                        shell.send_prompt_text(&question, window, cx);
                    })),
                );
                if let Some(url) = open_maps_url {
                    actions = actions.child(
                        design::button(
                            SharedString::from(format!("place-callout-maps-{path}-{idx}")),
                            "Open in Maps",
                            cx,
                        )
                        .small()
                        .on_click(move |_, _, cx| cx.open_url(&url)),
                    );
                }
                v_flex()
                    .id(SharedString::from(format!("place-callout-{path}")))
                    .test_support()
                    .w(t.map.width)
                    .max_w_full()
                    .p(t.space.small)
                    .gap(t.space.compact)
                    .sovra_surface(Surface::Matte, cx)
                    .child(
                        div()
                            .sovra_text(TextRole::SectionTitle, cx)
                            .child(place.name.clone()),
                    )
                    .children((!place.area.is_empty()).then(|| {
                        div()
                            .sovra_text(TextRole::Caption, cx)
                            .text_color(t.text_secondary)
                            .child(place.area.clone())
                    }))
                    .child(actions)
            });

        v_flex()
            .w_full()
            .min_w_0()
            .gap(t.space.compact)
            .child(map_box)
            .children(callout)
    });

    let mut rows = Vec::new();
    for (index, place) in places.iter().enumerate() {
        let name = place.name.clone();
        let area = place.area.clone();
        let description = place.description.clone();
        let number = pin_numbers.get(index).copied().flatten();
        let is_selected = selected_pin == Some(index);
        let badge = if let Some(n) = number {
            div()
                .flex_shrink_0()
                .w(t.map.pin_size)
                .h(t.map.pin_size)
                .flex()
                .items_center()
                .justify_center()
                .rounded(t.radius.pill)
                .bg(if is_selected {
                    t.map.pin_selected_bg
                } else {
                    t.map.pin_bg
                })
                .text_color(if is_selected {
                    t.map.pin_selected_fg
                } else {
                    t.map.pin_fg
                })
                .sovra_text(TextRole::Caption, cx)
                .child(n.to_string())
        } else {
            div()
                .flex_shrink_0()
                .w(t.map.pin_size)
                .h(t.map.pin_size)
                .flex()
                .items_center()
                .justify_center()
                .rounded(t.radius.pill)
                .sovra_surface(Surface::Matte, cx)
                .text_color(t.text_secondary)
                .sovra_text(TextRole::Caption, cx)
                .child("•")
        };

        let prompt = name.clone();
        let mut header = h_flex()
            .w_full()
            .min_w_0()
            .flex_wrap()
            .items_center()
            .gap(t.space.small)
            .child(badge)
            .child(
                design::button(
                    SharedString::from(format!("place-open-{path}-{index}")),
                    name.clone(),
                    cx,
                )
                .on_click(cx.listener(move |shell, _, window, cx| {
                    shell.send_prompt_text(&prompt, window, cx);
                }))
                .map(design::in_sight),
            );
        if let Some((lat, lon)) = place.coordinates() {
            let url = sovra_core::map::osm_place_url(lat, lon, 16);
            header = header.child(
                design::button(
                    SharedString::from(format!("place-maps-{path}-{index}")),
                    "Open in Maps",
                    cx,
                )
                .small()
                .accessibility_label(format!("Open {name} in Maps"))
                .on_click(move |_, _, cx| cx.open_url(&url)),
            );
        }

        let mut row = v_flex()
            .w_full()
            .min_w_0()
            .p(t.space.small)
            .gap(t.space.compact)
            .sovra_surface(
                if is_selected {
                    Surface::Matte
                } else {
                    Surface::Subtle
                },
                cx,
            )
            .child(header);
        if !area.is_empty() {
            row = row.child(
                div()
                    .id(SharedString::from(format!("place-area-{path}-{index}")))
                    .test_support()
                    .aria_label(area.clone())
                    .min_w_0()
                    .sovra_text(TextRole::Caption, cx)
                    .text_color(t.text_secondary)
                    .child(area),
            );
        }
        if !description.is_empty() {
            row = row.child(
                div()
                    .id(SharedString::from(format!("place-note-{path}-{index}")))
                    .test_support()
                    .aria_label(description.clone())
                    .min_w_0()
                    .sovra_text(TextRole::Body, cx)
                    .child(description),
            );
        }
        rows.push(row);
    }

    v_flex()
        .w_full()
        .min_w_0()
        .gap(t.space.small)
        .children(map_section)
        .children(rows)
        .into_any_element()
}

fn render_image(
    name: &str,
    bytes: Option<&[u8]>,
    path: &str,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let t = design::tokens(cx);
    let picture = bytes.and_then(|bytes| {
        let kind = sovra_core::picture_kind(bytes)?;
        let image = Arc::new(Image::from_bytes(image_format(kind), bytes.to_vec()));
        Some(
            img(image)
                .size(t.layout.attachment_preview)
                .flex_shrink_0()
                .rounded(t.radius.button),
        )
    });
    v_flex()
        .id(SharedString::from(format!("surface-image-{path}")))
        .test_support()
        .aria_label(name.to_owned())
        .w_full()
        .min_w_0()
        .gap(t.space.small)
        .children(picture)
        .child(
            div()
                .min_w_0()
                .sovra_text(TextRole::Body, cx)
                .child(name.to_owned()),
        )
        .into_any_element()
}

fn render_chart(
    title: &str,
    kind: ChartKind,
    values: &[ChartValue],
    path: &str,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let t = design::tokens(cx);
    let peak = values
        .iter()
        .map(|value| value.value_milli.saturating_abs())
        .max()
        .unwrap_or(0);
    let rows: Vec<ChartPoint> = values
        .iter()
        .map(|value| ChartPoint {
            label: SharedString::from(value.label.clone()),
            value: milli_units(value.value_milli),
        })
        .collect();
    let plot = (rows.len() >= 2).then(|| chart_plot(kind, rows, path, cx));
    let ink = match kind {
        ChartKind::Bar => cx.theme().chart_2,
        ChartKind::Line => cx.theme().chart_1,
    };
    let labels = values.iter().enumerate().map(|(index, value)| {
        h_flex()
            .w_full()
            .min_w_0()
            .gap(t.space.small)
            .items_center()
            .child(
                div()
                    .id(SharedString::from(format!(
                        "surface-chart-label-{path}-{index}"
                    )))
                    .test_support()
                    .aria_label(value.label.clone())
                    .min_w_0()
                    .sovra_text(TextRole::Body, cx)
                    .child(value.label.clone()),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h(t.space.small)
                    .rounded(t.radius.pill)
                    .bg(t.graph.backdrop)
                    .child(
                        div()
                            .h_full()
                            .w(relative(bar_share(value.value_milli, peak)))
                            .rounded(t.radius.pill)
                            .bg(ink),
                    ),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .sovra_text(TextRole::Caption, cx)
                    .child(show_number(value.value_milli)),
            )
    });
    v_flex()
        .w_full()
        .min_w_0()
        .gap(t.space.small)
        .child(
            div()
                .id(SharedString::from(format!("surface-chart-title-{path}")))
                .test_support()
                .aria_label(title.to_owned())
                .sovra_text(TextRole::SectionTitle, cx)
                .child(title.to_owned()),
        )
        .children(plot)
        .children(labels)
        .into_any_element()
}

#[derive(Clone)]
struct ChartPoint {
    label: SharedString,
    value: f64,
}

fn chart_plot(
    kind: ChartKind,
    rows: Vec<ChartPoint>,
    path: &str,
    cx: &gpui_kit::App,
) -> AnyElement {
    let t = design::tokens(cx);
    let id = SharedString::from(format!("surface-chart-plot-{path}"));
    let drawn = match kind {
        ChartKind::Bar => BarChart::<ChartPoint, SharedString, f64>::new(rows)
            .id(id)
            .band(|row: &ChartPoint| row.label.clone())
            .value(|row: &ChartPoint| row.value)
            .interactive(false)
            .appear(false)
            .into_any_element(),
        ChartKind::Line => LineChart::<ChartPoint, SharedString, f64>::new(rows)
            .id(id)
            .x(|row: &ChartPoint| row.label.clone())
            .y(|row: &ChartPoint| row.value)
            .stroke(cx.theme().chart_1)
            .linear()
            .dot()
            .interactive(false)
            .appear(false)
            .into_any_element(),
    };
    div()
        .w_full()
        .h(t.training.chart_compact_height)
        .min_w_0()
        .child(drawn)
        .into_any_element()
}

fn image_format(kind: PictureKind) -> ImageFormat {
    match kind {
        PictureKind::Png => ImageFormat::Png,
        PictureKind::Jpeg => ImageFormat::Jpeg,
        PictureKind::Gif => ImageFormat::Gif,
        PictureKind::Webp => ImageFormat::Webp,
        PictureKind::Bmp => ImageFormat::Bmp,
        PictureKind::Svg => ImageFormat::Svg,
    }
}

fn bar_share(value: i64, peak: i64) -> f32 {
    if peak <= 0 {
        return 0.;
    }
    #[expect(
        clippy::cast_precision_loss,
        reason = "bar length is a drawing of the number, not a stored quantity"
    )]
    let share = (value.saturating_abs() as f32) / (peak as f32);
    share.clamp(0., 1.)
}

fn milli_units(milli: i64) -> f64 {
    #[expect(
        clippy::cast_precision_loss,
        reason = "the chart draws the number; the saved value stays in thousandths"
    )]
    {
        milli as f64 / 1000.0
    }
}

fn show_number(milli: i64) -> String {
    let negative = milli < 0;
    let milli = milli.unsigned_abs();
    let whole = milli / 1000;
    let frac = milli % 1000;
    let body = if frac == 0 {
        whole.to_string()
    } else {
        let digits = format!("{frac:03}");
        let trimmed = digits.trim_end_matches('0');
        format!("{whole}.{trimmed}")
    };
    if negative { format!("-{body}") } else { body }
}

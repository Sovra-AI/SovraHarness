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
    AnyElement, Context, Image, ImageFormat, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _,
    TestSupportExt as _, div, img,
};
use sovra_core::{ChartKind, ChartValue, MapPlace, PictureKind, UiComponent};
use std::sync::Arc;

pub(crate) fn render_surface(
    components: &[UiComponent],
    index: usize,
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
            components
                .iter()
                .enumerate()
                .map(|(i, component)| render_component(component, &format!("{index}-{i}"), cx)),
        )
        .into_any_element()
}

fn render_component(component: &UiComponent, path: &str, cx: &mut Context<Shell>) -> AnyElement {
    let t = design::tokens(cx);
    let children = |items: &[UiComponent], cx: &mut Context<Shell>| -> Vec<AnyElement> {
        items
            .iter()
            .enumerate()
            .map(|(i, item)| render_component(item, &format!("{path}-{i}"), cx))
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
        UiComponent::Places { places } => render_places(places, path, cx),
        UiComponent::Image { name, bytes } => render_image(name, bytes.as_deref(), path, cx),
        UiComponent::Chart {
            title,
            kind,
            values,
        } => render_chart(title, *kind, values, path, cx),
    }
}

/// A square of the places that have coordinates, then every place by name.
/// Choosing one sends only the name a person can read.
fn render_places(places: &[MapPlace], path: &str, cx: &mut Context<Shell>) -> AnyElement {
    let t = design::tokens(cx);
    let laid = sovra_core::layout_places(places);
    let map_size = t.training.chart_height;
    let mut markers = Vec::new();
    let mut rows = Vec::new();
    for (index, place) in laid.iter().enumerate() {
        let name = place.name.clone();
        let area = place.area.clone();
        let description = place.description.clone();
        if let (Some(x), Some(y)) = (place.x, place.y) {
            let prompt = name.clone();
            markers.push(
                div()
                    .id(SharedString::from(format!("place-marker-{path}-{index}")))
                    .test_support()
                    .aria_label(name.clone())
                    .absolute()
                    .left(along(map_size, x))
                    .top(along(map_size, y))
                    .child(
                        design::button(
                            SharedString::from(format!("place-pin-{path}-{index}")),
                            name.clone(),
                            cx,
                        )
                        .small()
                        .on_click(cx.listener(move |shell, _, window, cx| {
                            shell.send_prompt_text(&prompt, window, cx);
                        }))
                        .map(design::in_sight),
                    ),
            );
        }
        let prompt = name.clone();
        let mut row = v_flex().min_w_0().gap(t.space.compact).child(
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
        if !area.is_empty() {
            row = row.child(
                div()
                    .id(SharedString::from(format!("place-area-{path}-{index}")))
                    .test_support()
                    .aria_label(area.clone())
                    .min_w_0()
                    .sovra_text(TextRole::Caption, cx)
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
        .child(
            div()
                .id(SharedString::from(format!("place-map-{path}")))
                .test_support()
                .aria_label("Map of places")
                .relative()
                .w(map_size)
                .h(map_size)
                .max_w_full()
                .rounded(t.radius.card)
                .border_1()
                .border_color(cx.theme().border)
                .bg(t.graph.backdrop)
                .children(markers),
        )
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
                            .w(gpui_kit::relative(bar_share(value.value_milli, peak)))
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

/// A 0..=1 layout fraction, measured from the top-left of `span`.
fn along(span: gpui_kit::Rems, unit: f64) -> gpui_kit::Rems {
    let unit = if unit.is_finite() {
        unit.clamp(0.0, 1.0)
    } else {
        0.5
    };
    #[expect(
        clippy::cast_possible_truncation,
        reason = "a fraction from 0 to 1 times a rem size fits in f32"
    )]
    gpui_kit::Rems(span.0 * unit as f32)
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

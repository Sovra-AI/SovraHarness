//! What floats over the picture: the bar with the way back and the tools, what
//! can be shown or hidden, the point that is open, what goes on, and the zoom.
//! Each is one layer of glass, and they are laid out in one column so that none
//! comes to lie on another.
use super::{Layer, MapView, OptionKey, Say, Shell, drawing, layer_colours, words};
use crate::design::{self, SovraStyled as _, Surface, TextRole};
use crate::projects_view::parts;
use gpui_kit::assets::IconName;
use gpui_kit::component::{
    Disableable as _, Selectable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    checkbox::Checkbox,
    h_flex,
    input::Input,
    v_flex,
};
use gpui_kit::{
    AnyElement, App, Context, Div, Hsla, InteractiveElement as _, IntoElement, KeyDownEvent,
    ParentElement as _, Rems, Role, SharedString, Stateful, StatefulInteractiveElement as _,
    Styled as _, TestSupportExt as _, div, prelude::FluentBuilder as _, relative,
};

/// How many lines the list and the links of a point show at a time.
const LINES: usize = 24;
const LINKS: usize = 16;

/// What the bar takes off the top of the map.
pub(super) fn bar_room(cx: &App) -> Rems {
    let t = design::tokens(cx);
    Rems(t.layout.control_height.0 + t.space.small.0 * 2. + t.space.compact.0 * 2.)
}

/// What the zoom bar takes off the bottom of it.
pub(super) fn zoom_room(cx: &App) -> Rems {
    let t = design::tokens(cx);
    Rems(t.layout.compact_control_height.0 + t.space.small.0 * 2. + t.space.compact.0 * 2.)
}

/// One piece of glass. A press or the wheel on it never reaches the map.
fn glass(id: &'static str, cx: &App) -> gpui_kit::base::ObservedElement<Stateful<Div>> {
    let t = design::tokens(cx);
    div()
        .id(id)
        .test_support()
        .occlude()
        .min_w_0()
        .sovra_surface(Surface::Glass, cx)
        .rounded(t.radius.panel)
}

pub(crate) fn render(shell: &Shell, cx: &mut Context<Shell>) -> impl IntoElement + use<> {
    let s = &shell.knowledge_map;
    let t = design::tokens(cx);
    let wide = s.width.fits_detail_pane();
    let listed = s.on(OptionKey::List);
    let open = s.selected_index();
    // A narrow window has room for one of the two.
    let details = open.filter(|_| wide || !s.filters_open);
    let mut middle = h_flex()
        .w_full()
        .flex_1()
        .min_h_0()
        .min_w_0()
        .items_start()
        .gap(t.space.small);
    if s.filters_open {
        middle = middle.child(filters(s, wide, cx));
    }
    let nothing = nothing(s, cx).filter(|_| wide || !s.filters_open);
    // Without a picture there is nothing to zoom.
    let zooms = !listed && nothing.is_none() && (wide || !s.filters_open);
    if let Some(nothing) = nothing {
        middle = middle.child(nothing);
    } else if listed && (wide || !s.filters_open) {
        middle = middle.child(record_list(s, cx));
    } else {
        middle = middle.child(div().flex_1());
    }
    if let Some(i) = details.filter(|_| wide) {
        middle = middle.child(inspector(s, i, wide, cx));
    }
    let over = v_flex()
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .p(t.space.small)
        .gap(t.space.small)
        .child(bar(s, cx))
        .children(happening(s, cx))
        .child(middle)
        .when(zooms, |over| over.child(zoom_bar(s, cx)))
        .when_some(details.filter(|_| !wide), |over, i| {
            over.child(inspector(s, i, wide, cx))
        });
    div()
        .id("all-knowledge-map")
        .test_support()
        .role(Role::Group)
        .aria_label("The whole map")
        // What holds the keyboard when the button that was pressed is gone.
        .focusable()
        .on_key_down(cx.listener(|shell, event: &KeyDownEvent, _, cx| {
            if event.keystroke.key != "escape" {
                return;
            }
            let s = &mut shell.knowledge_map;
            if s.filters_open {
                s.filters_open = false;
            } else if s.selected.is_some() {
                s.deselect();
            } else {
                return;
            }
            cx.stop_propagation();
            cx.notify();
        }))
        .relative()
        .size_full()
        .flex_1()
        .min_h_0()
        .min_w_0()
        .overflow_hidden()
        .bg(t.graph.backdrop)
        .child(design::width_probe(cx, |s| &mut s.knowledge_map.width))
        .when(!listed, |page| page.child(drawing::canvas_view(shell, cx)))
        .child(over)
}

/// How much is drawn, in words.
fn count(s: &MapView, cx: &App) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let counted = |count: usize, one: &str, more: &str| {
        let digits = sovra_core::file_index::ontology::group_digits(count as u64);
        format!("{digits} {}", if count == 1 { one } else { more })
    };
    let words = SharedString::from(format!(
        "{} · {}",
        counted(s.visible_nodes, "point", "points"),
        counted(s.visible_edges, "line", "lines")
    ));
    div()
        .id("atlas-count")
        .test_support()
        .role(Role::Note)
        .aria_label(words.clone())
        .min_w_0()
        .truncate()
        .sovra_text(TextRole::Detail, cx)
        .text_color(t.text_secondary)
        .child(words)
}

fn bar(s: &MapView, cx: &mut Context<Shell>) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let compact = s.width == design::WidthClass::Compact;
    let listed = s.on(OptionKey::List);
    let back = design::button(
        "atlas-close",
        if compact { "Back" } else { "Back to Knowledge" },
        cx,
    )
    .ghost()
    .small()
    .min_h(t.layout.compact_control_height)
    .icon(IconName::ChevronLeft)
    .flex_shrink_0()
    .accessibility_label("Back to Knowledge")
    .on_click(cx.listener(|shell, _, _, cx| {
        shell.knowledge_map.close();
        cx.notify();
    }));
    // In a narrow window a tool is its picture, and says its name on its own.
    let tool = |id: &'static str, icon: IconName, name: &'static str, on: bool| -> Button {
        if compact {
            design::quiet_icon_button(id, icon, name, cx)
        } else {
            design::button(id, name, cx)
                .ghost()
                .small()
                .min_h(t.layout.compact_control_height)
                .icon(icon)
        }
        .flex_shrink_0()
        .selected(on)
        .toggled(on)
    };
    let filters = tool(
        "atlas-filters",
        IconName::Search,
        "Search and filters",
        s.filters_open,
    )
    .on_click(cx.listener(|shell, _, _, cx| {
        let s = &mut shell.knowledge_map;
        s.filters_open = !s.filters_open;
        cx.notify();
    }));
    let list = tool("atlas-list", IconName::List, "Read as a list", listed)
        .on_click(cx.listener(|shell, _, _, cx| toggle(shell, OptionKey::List, cx)));
    glass("atlas-bar", cx)
        .role(Role::Toolbar)
        .aria_label("Tools for the map")
        .flex()
        .items_center()
        .w_full()
        .flex_shrink_0()
        .gap(t.space.compact)
        .p(t.space.compact)
        .child(back)
        .child(
            h_flex()
                .flex_1()
                .min_w_0()
                .items_baseline()
                .gap(t.space.small)
                .child(
                    div()
                        .id("atlas-title")
                        .test_support()
                        .role(Role::Heading)
                        .aria_label("The whole map")
                        .min_w_0()
                        .truncate()
                        .sovra_text(TextRole::SectionTitle, cx)
                        .child("The whole map"),
                )
                .when(!compact && !s.bare, |title| title.child(count(s, cx))),
        )
        .child(filters)
        .child(list)
}

/// Turns one way of showing the map on or off.
fn toggle(shell: &mut Shell, option: OptionKey, cx: &mut Context<Shell>) {
    let state = &mut shell.knowledge_map;
    if !state.options.remove(&option) {
        state.options.insert(option);
    }
    state.page = 0;
    state.neighbours = 0;
    match option {
        OptionKey::History => return shell.show_what_is_new(cx),
        OptionKey::LinkedLayout => state.rebuild(),
        _ => state.filter(),
    }
    cx.notify();
}

/// What goes on, what went wrong, and what is new, each with what can be done
/// about it.
fn happening(s: &MapView, cx: &mut Context<Shell>) -> Vec<AnyElement> {
    const HERE: [&str; 2] = ["atlas-happening", "atlas-status"];
    let t = design::tokens(cx);
    let mut lines = Vec::new();
    let again = |cx: &mut Context<Shell>| {
        design::calm_button("atlas-retry", "Try again", cx)
            .small()
            .flex_shrink_0()
            .on_click(cx.listener(|shell, _, _, cx| shell.try_map_again(cx)))
    };
    let line = |ids: [&'static str; 2], words: SharedString, press: Option<Button>, cx: &App| {
        let [ground, id] = ids;
        glass(ground, cx)
            .flex()
            .flex_wrap()
            .items_center()
            .self_start()
            .flex_shrink_0()
            .max_w_full()
            .gap(t.space.small)
            .px(t.space.medium)
            .py(t.space.compact)
            .child(
                design::announced(
                    div()
                        .id(id)
                        .test_support()
                        .role(Role::Status)
                        .aria_label(words.clone()),
                )
                .min_w_0()
                .max_w(t.layout.reading_width)
                .whitespace_normal()
                .sovra_text(TextRole::Detail, cx)
                .child(design::paragraph(words)),
            )
            .children(press)
            .into_any_element()
    };
    match &s.say {
        Say::Nothing => {}
        Say::Working => {
            let words = match s.queue.len() {
                0 => "Looking up what Sovra knows…".to_owned(),
                1 => "Looking up what Sovra knows… 1 part to go.".to_owned(),
                left => format!("Looking up what Sovra knows… {left} parts to go."),
            };
            let stop = design::calm_button("atlas-stop", "Stop", cx)
                .small()
                .flex_shrink_0()
                .on_click(cx.listener(|shell, _, _, cx| shell.stop_map(cx)));
            lines.push(line(HERE, words.into(), Some(stop), cx));
        }
        Say::Told(words) => {
            lines.push(line(HERE, words.clone().into(), None, cx));
        }
        Say::Stopped(_) => {
            let again = again(cx);
            lines.push(line(
                HERE,
                "Stopped. What is drawn already stays.".into(),
                Some(again),
                cx,
            ));
        }
        Say::Failed(error, _) => {
            let again = again(cx).into_any_element();
            lines.push(
                glass("atlas-problem", cx)
                    .self_start()
                    .flex_shrink_0()
                    .max_w(t.layout.reading_width)
                    .child(parts::problem(
                        "atlas-status",
                        error.clone(),
                        Some(again),
                        cx,
                    ))
                    .into_any_element(),
            );
        }
    }
    if s.newer && s.pending.is_none() {
        let show = design::calm_button("atlas-show-new", "Show what is new", cx)
            .small()
            .flex_shrink_0()
            .on_click(cx.listener(|shell, _, _, cx| shell.show_what_is_new(cx)));
        lines.push(line(
            ["atlas-news", "atlas-newer"],
            "Something changed since this map was drawn.".into(),
            Some(show),
            cx,
        ));
    }
    lines
}

/// Why the map is empty, and where to begin.
fn nothing(s: &MapView, cx: &mut Context<Shell>) -> Option<AnyElement> {
    if s.pending.is_some() || matches!(s.say, Say::Failed(..) | Say::Stopped(_)) {
        return None;
    }
    let t = design::tokens(cx);
    let all_hidden = s.hidden.len() == Layer::ALL.len();
    if !all_hidden && !s.bare {
        return None;
    }
    let (title, words) = if all_hidden {
        (
            "Nothing is switched on",
            "Every part of what Sovra knows is switched off, so there is nothing to draw.",
        )
    } else {
        (
            "There is nothing to draw yet",
            "The map shows what Sovra knows as points, with a line between what belongs together. Add a folder, or tell Sovra something, and it appears here.",
        )
    };
    let mut presses = h_flex()
        .w_full()
        .min_w_0()
        .flex_wrap()
        .justify_center()
        .gap(t.space.small);
    if all_hidden {
        presses = presses.child(design::in_sight(
            design::primary_button("atlas-show-all", "Switch everything on", cx).on_click(
                cx.listener(|shell, _, _, cx| {
                    let s = &mut shell.knowledge_map;
                    s.hidden.clear();
                    s.filter();
                    cx.notify();
                }),
            ),
        ));
    } else {
        presses = presses
            .child(design::in_sight(
                design::primary_button("atlas-add-folder", "Add a folder", cx).on_click(
                    cx.listener(|shell, _, window, cx| {
                        shell.open_knowledge(crate::knowledge_view::KnowledgePlace::Folders, cx);
                        shell.choose_index_folder(window, cx);
                    }),
                ),
            ))
            .child(design::in_sight(
                design::calm_button("atlas-tell", "Tell Sovra something", cx).on_click(
                    cx.listener(|shell, _, window, cx| shell.tell_sovra_something(window, cx)),
                ),
            ));
    }
    Some(
        v_flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .min_h_0()
            .items_center()
            .justify_center()
            .child(
                glass("atlas-empty", cx)
                    .role(Role::Group)
                    .aria_label(format!("{title}. {words}"))
                    .flex()
                    .flex_col()
                    .items_center()
                    .max_w(t.layout.detail_width)
                    .max_h_full()
                    .overflow_y_scroll()
                    .gap(t.space.small)
                    .p(t.space.large)
                    .text_center()
                    .child(
                        div()
                            .w_full()
                            .whitespace_normal()
                            .sovra_text(TextRole::Title, cx)
                            .child(title),
                    )
                    .child(
                        div()
                            .w_full()
                            .whitespace_normal()
                            .sovra_text(TextRole::Body, cx)
                            .text_color(t.text_secondary)
                            .child(design::paragraph(words)),
                    )
                    .child(presses),
            )
            .into_any_element(),
    )
}

/// The dot a collection is drawn with.
fn swatch(colour: Hsla, cx: &App) -> Div {
    let t = design::tokens(cx);
    div()
        .flex_shrink_0()
        .size(t.graph.legend_swatch)
        .rounded(t.radius.pill)
        .bg(colour)
}

fn part_title(words: &'static str, cx: &App) -> impl IntoElement + use<> {
    div()
        .id(words)
        .test_support()
        .role(Role::Heading)
        .aria_label(words)
        .sovra_text(TextRole::SectionTitle, cx)
        .child(words)
}

/// Finding something, and what the map shows.
fn filters(s: &MapView, wide: bool, cx: &mut Context<Shell>) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let colours = layer_colours(&t);
    let busy = s.pending.is_some();
    let find = v_flex()
        .w_full()
        .min_w_0()
        .gap(t.space.small)
        .child(part_title("Find", cx))
        .child(
            Input::new(&s.query)
                .id("atlas-search")
                .cleanable(true)
                .aria_label("Find something on the map, or look for it everywhere"),
        )
        .child(
            h_flex()
                .w_full()
                .min_w_0()
                .flex_wrap()
                .gap(t.space.small)
                .child(design::in_sight(
                    design::calm_button("atlas-find", "Find on the map", cx)
                        .on_click(cx.listener(|shell, _, _, cx| shell.find_on_map(cx))),
                ))
                .child(design::in_sight(
                    design::calm_button("atlas-add-search", "Look everywhere", cx)
                        .disabled(busy)
                        .tooltip("Adds what Sovra finds in your files and in what it remembers")
                        .on_click(cx.listener(|shell, _, _, cx| shell.search_knowledge_map(cx))),
                )),
        );
    let collections = Layer::ALL.map(|layer| {
        h_flex()
            .w_full()
            .min_w_0()
            .items_center()
            .gap(t.space.small)
            .child(swatch(colours[layer as usize], cx))
            .child(
                Checkbox::new(("atlas-layer", layer as usize))
                    .cursor_pointer()
                    .label(words::collection(layer))
                    .checked(!s.hidden.contains(&layer))
                    .on_click(cx.listener(move |shell, _, _, cx| {
                        shell.knowledge_map.toggle_collection(layer);
                        cx.notify();
                    })),
            )
    });
    let ways = [
        ("atlas-labels", "Names", OptionKey::Labels),
        (
            "atlas-membership",
            "Lines to the collections",
            OptionKey::Membership,
        ),
        (
            "atlas-relations",
            "Lines between things",
            OptionKey::Relationships,
        ),
        (
            "atlas-layout",
            "Put what is linked close together",
            OptionKey::LinkedLayout,
        ),
        (
            "atlas-history",
            "Also what was replaced",
            OptionKey::History,
        ),
    ]
    .map(|(id, label, option)| {
        Checkbox::new(id)
            .cursor_pointer()
            .label(label)
            .checked(s.on(option))
            .on_click(cx.listener(move |shell, _, _, cx| toggle(shell, option, cx)))
    });
    let more = h_flex()
        .w_full()
        .min_w_0()
        .flex_wrap()
        .gap(t.space.small)
        .child(design::in_sight(
            design::calm_button("atlas-draw-more", "Draw more", cx)
                .disabled(busy)
                .tooltip("Draws more of every collection that is switched on")
                .on_click(cx.listener(|shell, _, _, cx| shell.draw_more_collections(cx))),
        ))
        .child(design::in_sight(
            design::calm_button("atlas-refresh", "Draw it again", cx)
                .icon(IconName::RefreshCw)
                .disabled(busy)
                .tooltip("Looks everything up again. The map stays where it is")
                .on_click(cx.listener(|shell, _, _, cx| shell.show_what_is_new(cx))),
        ));
    glass("atlas-filter-scroll", cx)
        .role(Role::ScrollView)
        .aria_label("Search and filters")
        .flex_shrink_0()
        .max_h_full()
        .map(|panel| {
            if wide {
                panel.w(t.layout.inspector_width)
            } else {
                panel.w_full()
            }
        })
        .overflow_y_scroll()
        .p(t.space.medium)
        .child(
            v_flex()
                .w_full()
                .min_w_0()
                .gap(t.space.large)
                .when(s.width == design::WidthClass::Compact, |panel| {
                    panel.when(!s.bare, |panel| panel.child(count(s, cx)))
                })
                .child(find)
                .child(
                    v_flex()
                        .w_full()
                        .min_w_0()
                        .gap(t.space.small)
                        .child(part_title("What the map shows", cx))
                        .children(collections),
                )
                .child(
                    v_flex()
                        .w_full()
                        .min_w_0()
                        .gap(t.space.small)
                        .child(part_title("How it is drawn", cx))
                        .children(ways),
                )
                .child(more),
        )
}

fn zoom_bar(s: &MapView, cx: &mut Context<Shell>) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let level = SharedString::from(format!("{:.0}%", s.camera.zoom * 100.));
    let step = t.graph.zoom_step;
    glass("atlas-zoom", cx)
        .role(Role::Toolbar)
        .aria_label("Zoom")
        .flex()
        .items_center()
        .self_end()
        .flex_shrink_0()
        .max_w_full()
        .gap(t.space.compact)
        .p(t.space.compact)
        .when(s.width >= design::WidthClass::Large, |bar| {
            bar.child(
                div()
                    .min_w_0()
                    .truncate()
                    .px(t.space.small)
                    .sovra_text(TextRole::Detail, cx)
                    .text_color(t.text_secondary)
                    .child("Scroll to zoom, drag to move"),
            )
        })
        .child(
            design::quiet_icon_button("atlas-out", IconName::Minus, "Zoom out", cx).on_click(
                cx.listener(move |shell, _, _, cx| {
                    drawing::zoom(shell, step.recip(), None, cx);
                }),
            ),
        )
        .child(
            div()
                .id("atlas-zoom-level")
                .test_support()
                .role(Role::Status)
                .aria_label(level.clone())
                .flex_shrink_0()
                .sovra_text(TextRole::Detail, cx)
                .child(level),
        )
        .child(
            design::quiet_icon_button("atlas-in", IconName::Plus, "Zoom in", cx)
                .on_click(cx.listener(move |shell, _, _, cx| drawing::zoom(shell, step, None, cx))),
        )
        .child(
            design::button("atlas-fit", "Show all", cx)
                .ghost()
                .small()
                .min_h(t.layout.compact_control_height)
                .flex_shrink_0()
                .on_click(cx.listener(|shell, _, _, cx| drawing::fit(shell, cx))),
        )
}

/// "Previous" and "next" for a long list, and where in it a person is.
fn pages(
    ids: [&'static str; 2],
    page: usize,
    of: usize,
    turn: fn(&mut MapView) -> &mut usize,
    cx: &mut Context<Shell>,
) -> Option<impl IntoElement + use<>> {
    (of > 1).then(|| {
        let t = design::tokens(cx);
        let mut row = h_flex()
            .w_full()
            .min_w_0()
            .flex_wrap()
            .items_center()
            .gap(t.space.small);
        for (id, label, next, can) in [
            (ids[0], "Previous page", page.saturating_sub(1), page > 0),
            (ids[1], "Next page", page + 1, page + 1 < of),
        ] {
            row = row.child(design::in_sight(
                design::calm_button(id, label, cx)
                    .small()
                    .disabled(!can)
                    .on_click(cx.listener(move |shell, _, _, cx| {
                        *turn(&mut shell.knowledge_map) = next;
                        cx.notify();
                    })),
            ));
        }
        row.child(
            div()
                .sovra_text(TextRole::Detail, cx)
                .text_color(t.text_secondary)
                .child(format!("{} of {of}", page + 1)),
        )
    })
}

/// A line with the dot of its collection, what it is called, and a quieter word
/// on it.
fn point_line(
    id: impl Into<gpui_kit::ElementId>,
    colour: Hsla,
    name: SharedString,
    about: SharedString,
    here: bool,
    cx: &App,
) -> Button {
    let t = design::tokens(cx);
    design::button(id, "", cx)
        .ghost()
        .w_full()
        .h_auto()
        .justify_start()
        .px(t.space.small)
        .py(t.space.compact)
        .when(here, |line| line.bg(t.nav_active_background))
        .toggled(here)
        .accessibility_label(format!("{name}. {about}"))
        .child(
            h_flex()
                .w_full()
                .min_w_0()
                .items_center()
                .gap(t.space.small)
                .child(swatch(colour, cx))
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .items_start()
                        .child(
                            div()
                                .w_full()
                                .truncate()
                                .text_left()
                                .sovra_text(TextRole::Body, cx)
                                .child(name),
                        )
                        .child(
                            div()
                                .w_full()
                                .truncate()
                                .text_left()
                                .sovra_text(TextRole::Detail, cx)
                                .text_color(t.text_secondary)
                                .child(about),
                        ),
                ),
        )
}

/// Everything that is on the map, to read and to go through with the keyboard.
fn record_list(s: &MapView, cx: &mut Context<Shell>) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let colours = layer_colours(&t);
    let here = s.selected_index();
    let lines = s
        .scene
        .nodes
        .iter()
        .enumerate()
        .filter(|(i, _)| s.shown[*i])
        .skip(s.page * LINES)
        .take(LINES)
        .map(|(i, n)| {
            design::in_sight(
                point_line(
                    ("atlas-record", i),
                    colours[n.layer as usize],
                    n.label.clone().into(),
                    if n.hub {
                        "A collection".into()
                    } else {
                        words::collection(n.layer).into()
                    },
                    here == Some(i),
                    cx,
                )
                .on_click(cx.listener(move |shell, _, _, cx| {
                    shell.knowledge_map.select_index(i);
                    cx.notify();
                })),
            )
        })
        .collect::<Vec<_>>();
    let of = s.visible_nodes.div_ceil(LINES);
    let empty = lines.is_empty() && s.pending.is_none();
    div()
        .id("atlas-list-scroll")
        .test_support()
        .role(Role::ScrollView)
        .aria_label("Everything on the map")
        .flex_1()
        .min_w_0()
        .h_full()
        .min_h_0()
        .overflow_y_scroll()
        .child(
            v_flex()
                .w_full()
                .max_w(t.layout.reading_width)
                .mx_auto()
                .min_w_0()
                .gap(t.space.hair)
                .children(lines)
                .when(empty, |list| {
                    list.child(parts::quiet(
                        "atlas-list-none",
                        "There is nothing to list. Switch something on under Search and filters.",
                        None,
                        cx,
                    ))
                })
                .children(pages(
                    ["atlas-prev", "atlas-next"],
                    s.page,
                    of,
                    |s| &mut s.page,
                    cx,
                )),
        )
}

/// The point that is open: what it is, and what it is linked with.
fn inspector(
    s: &MapView,
    index: usize,
    wide: bool,
    cx: &mut Context<Shell>,
) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let colours = layer_colours(&t);
    let dot = &s.scene.nodes[index];
    let node = &s.data.nodes[&dot.id];
    let collection = if dot.hub {
        "A collection"
    } else {
        words::collection(node.layer)
    };
    let head = h_flex()
        .w_full()
        .min_w_0()
        .items_start()
        .gap(t.space.small)
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .child(
                    h_flex()
                        .min_w_0()
                        .items_center()
                        .gap(t.space.compact)
                        .child(swatch(colours[node.layer as usize], cx))
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .sovra_text(TextRole::Detail, cx)
                                .text_color(t.text_secondary)
                                .child(collection),
                        ),
                )
                .child(
                    div()
                        .id("atlas-selection")
                        .test_support()
                        .role(Role::Heading)
                        .aria_label(node.label.clone())
                        .w_full()
                        .min_w_0()
                        .whitespace_normal()
                        .sovra_text(TextRole::Title, cx)
                        .child(design::paragraph(node.label.clone())),
                ),
        )
        .child(
            design::quiet_icon_button("atlas-clear", IconName::X, "Close details", cx)
                .flex_shrink_0()
                .on_click(cx.listener(|shell, _, _, cx| {
                    shell.knowledge_map.deselect();
                    cx.notify();
                })),
        );
    let mut panel = v_flex()
        .w_full()
        .min_w_0()
        .gap(t.space.medium)
        .child(head)
        .when(!node.detail.is_empty(), |panel| {
            panel.child(
                div()
                    .id("atlas-selection-detail")
                    .test_support()
                    .role(Role::Note)
                    .aria_label(node.detail.clone())
                    .w_full()
                    .min_w_0()
                    .whitespace_normal()
                    .sovra_text(TextRole::Body, cx)
                    .child(design::paragraph(node.detail.clone())),
            )
        });
    let mut presses = h_flex().w_full().min_w_0().flex_wrap().gap(t.space.small);
    let mut any = false;
    if let Some(project) = s.data.project_ids.get(&dot.id) {
        let id = project.clone();
        any = true;
        presses = presses.child(design::in_sight(
            design::calm_button("atlas-open-project", "Open the project", cx)
                .on_click(cx.listener(move |shell, _, _, cx| shell.open_project(&id, cx))),
        ));
    }
    if let Some(Some(branch)) = s.data.branches.get(&dot.id) {
        let step = super::Step {
            owner: Some(dot.id.clone()),
            branch: branch.clone(),
        };
        any = true;
        presses = presses.child(design::in_sight(
            design::calm_button("atlas-expand", "Draw what belongs to it", cx)
                .disabled(s.pending.is_some())
                .on_click(cx.listener(move |shell, _, _, cx| shell.load_map(step.clone(), cx))),
        ));
    }
    if any {
        panel = panel.child(presses);
    }
    panel = panel.child(links(s, index, &colours, cx));
    glass("atlas-inspector-scroll", cx)
        .role(Role::ScrollView)
        .aria_label("Details")
        .flex_shrink_0()
        .overflow_y_scroll()
        .p(t.space.medium)
        .map(|glass| {
            if wide {
                glass.w(t.layout.inspector_width).max_h_full()
            } else {
                glass.w_full().max_h(relative(0.45))
            }
        })
        .child(panel)
}

/// What the open point is linked with. Pressing one goes there.
fn links(
    s: &MapView,
    index: usize,
    colours: &[Hsla; Layer::ALL.len()],
    cx: &mut Context<Shell>,
) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let (members, between) = (s.on(OptionKey::Membership), s.on(OptionKey::Relationships));
    let shown = s.scene.adjacent[index]
        .iter()
        .filter_map(|&j| {
            let e = &s.scene.edges[j];
            let outward = e.from == index;
            let other = if outward { e.to } else { e.from };
            (s.shown[other] && if e.membership { members } else { between })
                .then_some((j, other, outward))
        })
        .collect::<Vec<_>>();
    let of = shown.len().div_ceil(LINKS);
    let lines = shown
        .iter()
        .skip(s.neighbours * LINKS)
        .take(LINKS)
        .map(|&(j, other, outward)| {
            let there = &s.scene.nodes[other];
            design::in_sight(
                point_line(
                    ("atlas-link", j),
                    colours[there.layer as usize],
                    there.label.clone().into(),
                    words::how_linked(&s.scene.edges[j].label, outward)
                        .into_owned()
                        .into(),
                    false,
                    cx,
                )
                .on_click(cx.listener(move |shell, _, _, cx| {
                    shell.knowledge_map.follow_to(other);
                    cx.notify();
                })),
            )
        })
        .collect::<Vec<_>>();
    let none = lines.is_empty();
    v_flex()
        .w_full()
        .min_w_0()
        .gap(t.space.compact)
        .child(part_title("Linked with", cx))
        .child(
            Checkbox::new("atlas-focus")
                .cursor_pointer()
                .label("Show only these on the map")
                .checked(s.on(OptionKey::Focus))
                .on_click(cx.listener(|shell, _, _, cx| toggle(shell, OptionKey::Focus, cx))),
        )
        .when(none, |panel| {
            panel.child(parts::caption(
                "atlas-links-none",
                "Nothing that is drawn is linked with it.",
                cx,
            ))
        })
        .child(
            v_flex()
                .w_full()
                .min_w_0()
                .gap(t.space.hair)
                .children(lines),
        )
        .children(pages(
            ["atlas-fewer-links", "atlas-more-links"],
            s.neighbours,
            of,
            |s| &mut s.neighbours,
            cx,
        ))
}

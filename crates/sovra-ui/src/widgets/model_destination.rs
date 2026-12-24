//! Shared destination disclosure for background model work: a named service the
//! person authorizes, or the search helper that runs inside Sovra.

use gpui_kit::component::{button::Button, v_flex};
use gpui_kit::{
    Context, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, div,
};
use sovra_core::models::ModelDestination;

use crate::design::{self, SovraStyled as _, TextRole};

/// What the helper built into Sovra is called wherever it can be chosen.
pub(crate) const BUILT_IN_NAME: &str = "Built into Sovra";
/// Where it runs and what it costs, in the place a service shows its address.
pub(crate) const BUILT_IN_PLACE: &str = "Runs on this computer. Nothing is sent anywhere, nothing is downloaded and it costs nothing. It knows English best.";

/// The same row as [`choice`], for the helper that needs no service.
pub(crate) fn built_in_choice<T: 'static>(
    place_id: SharedString,
    button: Button,
    cx: &Context<T>,
) -> impl IntoElement + use<T> {
    let t = design::tokens(cx);
    v_flex()
        .id(SharedString::from(format!("{place_id}-card")))
        .test_support()
        .min_w_0()
        .w_full()
        .gap(t.space.compact)
        .child(
            div()
                .id(SharedString::from(format!("{place_id}-name")))
                .test_support()
                .aria_label(BUILT_IN_NAME)
                .min_w_0()
                .overflow_hidden()
                .sovra_text(TextRole::Body, cx)
                .child(BUILT_IN_NAME),
        )
        .child(
            div()
                .min_w_0()
                .sovra_text(TextRole::Caption, cx)
                .id(place_id)
                .test_support()
                .aria_label(BUILT_IN_PLACE)
                .child(BUILT_IN_PLACE),
        )
        .child(button)
}

pub(crate) fn choice<T: 'static>(
    target: &ModelDestination,
    destination_id: SharedString,
    button: Button,
    cx: &Context<T>,
) -> impl IntoElement + use<T> {
    let t = design::tokens(cx);
    v_flex()
        .id(SharedString::from(format!("{destination_id}-card")))
        .test_support()
        .min_w_0()
        .w_full()
        .gap(t.space.compact)
        .child(
            div()
                .id(SharedString::from(format!("{destination_id}-name")))
                .test_support()
                .aria_label(target.key.model_id.clone())
                .min_w_0()
                .overflow_hidden()
                .sovra_text(TextRole::Body, cx)
                .child(target.key.model_id.clone()),
        )
        .child(
            div()
                .min_w_0()
                .sovra_text(TextRole::Caption, cx)
                .id(destination_id)
                .test_support()
                .aria_label(target.base_url.clone())
                .child(target.base_url.clone()),
        )
        .child(button)
}

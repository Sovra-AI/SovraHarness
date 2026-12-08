//! The one "OK to train on" switch, the same wherever knowledge can carry it:
//! a folder, a piece of saved work, and About you.
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::{ElementId, Styled as _};

/// The words beside every training mark.
pub(crate) const LABEL: &str = "OK to train on";

/// A switched-off-by-default checkbox; callers add `on_click` and `disabled`.
pub(crate) fn checkbox(id: impl Into<ElementId>, checked: bool) -> Checkbox {
    Checkbox::new(id)
        .cursor_pointer()
        .label(LABEL)
        .checked(checked)
}

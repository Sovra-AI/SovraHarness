//! Shared searchable native choices for model filters and workspace controls.

use gpui_kit::component::{
    searchable_list::{SearchableListItem, SearchableVec},
    select::SelectState,
};
use gpui_kit::{
    App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _,
    TestSupportExt as _, Window, div,
};

#[derive(Debug, Clone)]
pub(crate) struct Choice {
    pub(crate) value: String,
    pub(crate) title: String,
    /// Whether a paired phone can read and press this row while its picker is open.
    readable: bool,
}

impl Choice {
    pub(crate) fn new(value: &str, title: &str) -> Self {
        Self {
            value: value.into(),
            title: title.into(),
            readable: false,
        }
    }

    /// An open picker reports only its search box, and nothing it holds: a phone
    /// cannot see its choices. A readable row names itself as a list option, so a
    /// phone can list the choices and press one. The row looks the same.
    pub(crate) fn readable(mut self) -> Self {
        self.readable = true;
        self
    }
}

impl SearchableListItem for Choice {
    type Value = String;
    fn title(&self) -> SharedString {
        self.title.clone().into()
    }
    fn value(&self) -> &String {
        &self.value
    }
    fn render(&self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let row = div().min_w_0().child(self.title());
        if self.readable {
            // The row's own handler takes the press: a phone presses the middle of
            // this, which lies inside the row.
            row.id(SharedString::from(format!("choice-{}", self.value)))
                .role(gpui_kit::Role::ListBoxOption)
                .aria_label(self.title())
                .test_support()
                .into_any_element()
        } else {
            row.into_any_element()
        }
    }
}

pub(crate) type Selector = SelectState<SearchableVec<Choice>>;

pub(crate) fn selector<V: 'static>(
    choices: Vec<Choice>,
    window: &mut Window,
    cx: &mut Context<V>,
) -> Entity<Selector> {
    cx.new(|cx| SelectState::new(SearchableVec::new(choices), None, window, cx).searchable(true))
}

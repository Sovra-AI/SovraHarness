//! Shared searchable native choices for model filters and workspace controls.

use gpui_kit::component::{
    searchable_list::{SearchableListItem, SearchableVec},
    select::SelectState,
};
use gpui_kit::{AppContext as _, Context, Entity, SharedString, Window};

#[derive(Debug, Clone)]
pub(crate) struct Choice {
    pub(crate) value: String,
    pub(crate) title: String,
}

impl Choice {
    pub(crate) fn new(value: &str, title: &str) -> Self {
        Self {
            value: value.into(),
            title: title.into(),
        }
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
}

pub(crate) type Selector = SelectState<SearchableVec<Choice>>;

pub(crate) fn selector<V: 'static>(
    choices: Vec<Choice>,
    window: &mut Window,
    cx: &mut Context<V>,
) -> Entity<Selector> {
    cx.new(|cx| SelectState::new(SearchableVec::new(choices), None, window, cx).searchable(true))
}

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

use crate::design::{self, SovraStyled as _, TextRole};

#[derive(Debug, Clone)]
pub(crate) struct Choice {
    pub(crate) value: String,
    pub(crate) title: String,
    /// A quieter second line under the title, and how it is read aloud; the title
    /// alone is what the closed picker shows and what search matches.
    detail: Option<(String, String)>,
    /// Whether a paired phone can read and press this row while its picker is open.
    readable: bool,
}

impl Choice {
    pub(crate) fn new(value: &str, title: &str) -> Self {
        Self {
            value: value.into(),
            title: title.into(),
            detail: None,
            readable: false,
        }
    }

    /// Adds a quieter line under the title: `shown` as it reads, `spoken` for a
    /// screen reader. An empty line adds nothing.
    pub(crate) fn detail(mut self, shown: String, spoken: String) -> Self {
        if !shown.trim().is_empty() {
            self.detail = Some((shown, spoken));
        }
        self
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
    fn render(&self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let mut row = div().min_w_0().child(self.title());
        if let Some((shown, _)) = &self.detail {
            row = row.flex().flex_col().child(
                div()
                    .min_w_0()
                    .truncate()
                    .sovra_text(TextRole::Caption, cx)
                    .text_color(design::tokens(cx).text_secondary)
                    .child(shown.clone()),
            );
        }
        let spoken: SharedString = match &self.detail {
            Some((_, spoken)) => format!("{}. {spoken}", self.title).into(),
            None => self.title(),
        };
        if self.readable {
            // The row's own handler takes the press: a phone presses the middle of
            // this, which lies inside the row.
            row.id(SharedString::from(format!("choice-{}", self.value)))
                .role(gpui_kit::Role::ListBoxOption)
                .aria_label(spoken)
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

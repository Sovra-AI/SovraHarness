//! What a session is called: the name over its conversation, and changing it there,
//! in the list of sessions or under More. A session of another program gets a name
//! only Sovra knows; that program's own records stay as they are.

use super::*;
use sovra_core::code::terminal_agents::{Agent, Name};

/// Whose name is being changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Named {
    /// A session started in Sovra.
    Here(String),
    /// A session of another program, by the id its row has.
    Elsewhere(String),
}

/// Where the box to type the name stands: there is one box, so it is in one place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Spot {
    /// Over the conversation.
    Heading,
    /// In the list of sessions, under the session's row.
    List,
    /// Under More, where paired phones look for it.
    More,
}

/// A name being typed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Renaming {
    who: Named,
    spot: Spot,
}

impl CodeView {
    /// Opens the box with the name the session has now, ready to be typed over.
    pub(super) fn start_naming(
        &mut self,
        who: Named,
        spot: Spot,
        now: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.pending.is_some()
            || (matches!(who, Named::Elsewhere(_))
                && crate::remote_control_view::is_remote_input(cx))
        {
            return;
        }
        self.title.update(cx, |input, cx| {
            input.set_value(now.to_owned(), window, cx);
        });
        self.panels.rename = Some(Renaming { who, spot });
        self.title.read(cx).focus_handle(cx).focus(window, cx);
        cx.notify();
    }

    /// Enter in the box, or **Save name**.
    pub(super) fn save_name(&mut self, cx: &mut Context<Self>) {
        let Some(renaming) = self.panels.rename.clone() else {
            return;
        };
        let name = self.title.read(cx).value().to_string();
        match renaming.who {
            // Closes when Sovra answers that it is saved; a name that cannot be used
            // is said above, and the box keeps it.
            Named::Here(session_id) => self.send(
                CodeCommand::Rename {
                    session_id,
                    title: name,
                },
                cx,
            ),
            Named::Elsewhere(agent) => {
                let name = Name(name);
                if let Err(reason) = name.checked() {
                    self.notice = Some(reason.into());
                } else {
                    self.notice = None;
                    self.panels.rename = None;
                    self.dispatch(CodeCommand::NameTerminalSession { agent, name }, cx);
                }
                cx.notify();
            }
        }
    }

    fn naming(&self, who: &Named, spot: Spot) -> bool {
        self.panels
            .rename
            .as_ref()
            .is_some_and(|renaming| renaming.spot == spot && renaming.who == *who)
    }

    /// The box itself, where the name of `who` is changed at `spot` just now.
    pub(super) fn name_box(
        &self,
        who: &Named,
        spot: Spot,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.naming(who, spot) {
            return None;
        }
        let t = design::tokens(cx);
        Some(
            h_flex()
                .w_full()
                .min_w_0()
                .flex_wrap()
                .items_center()
                .gap(t.space.small)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex_basis(t.layout.card_min_width)
                        .child(
                            Input::new(&self.title)
                                .id("code-session-name")
                                .aria_label("Session name")
                                .w_full(),
                        ),
                )
                .child(
                    design::primary_button("code-save-name", "Save name", cx)
                        .disabled(self.pending.is_some())
                        .on_click(cx.listener(|view, _, _, cx| view.save_name(cx))),
                )
                .child(
                    design::button("code-cancel-name", "Cancel", cx)
                        .ghost()
                        .on_click(cx.listener(|view, _, _, cx| {
                            view.panels.rename = None;
                            cx.notify();
                        })),
                )
                .into_any_element(),
        )
    }

    /// The pencil that opens the box.
    pub(super) fn name_button(
        &self,
        id: impl Into<gpui_kit::ElementId>,
        who: Named,
        spot: Spot,
        name: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let now = name.to_owned();
        design::button(id, "", cx)
            .ghost()
            .small()
            .flex_shrink_0()
            .icon(IconName::Pencil)
            .accessibility_label(format!("Rename {name}"))
            .tooltip("Give this session your own name")
            .disabled(self.pending.is_some())
            .on_click(cx.listener(move |view, _, window, cx| {
                view.start_naming(who.clone(), spot, &now, window, cx);
            }))
            .into_any_element()
    }

    /// The session's name over its conversation. A window too short for it keeps the
    /// room for the conversation; the name is under More and in the list there.
    pub(super) fn session_heading(
        &self,
        session: &CodeSessionSummary,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let t = design::tokens(cx);
        let who = Named::Here(session.id.clone());
        let naming = self.name_box(&who, Spot::Heading, cx);
        if naming.is_none() && !self.room_for_heading(cx) {
            return None;
        }
        // In the conversation's own column, so the name lines up with the
        // messages and the message box. No line under it: the room tells it apart.
        let row = h_flex()
            .w_full()
            .min_w_0()
            .items_center()
            .gap(t.space.small)
            .pt(t.cockpit.gap)
            .pb(t.space.compact);
        let placed = |row: gpui_kit::Div, cx: &mut Context<Self>| {
            design::chat_gutters(cx)
                .flex_shrink_0()
                .child(design::chat_frame(cx).child(row))
                .into_any_element()
        };
        if let Some(naming) = naming {
            return Some(placed(row.child(naming), cx));
        }
        let title = sovra_core::code::visible::visible(&session.title).into_owned();
        let row = row
            .child(
                div()
                    .id("code-session-heading")
                    .test_support()
                    .role(Role::Heading)
                    .aria_label(title.clone())
                    .min_w_0()
                    .truncate()
                    .sovra_text(TextRole::SectionTitle, cx)
                    .child(title.clone()),
            )
            .child(self.name_button("code-heading-rename", who, Spot::Heading, &title, cx));
        Some(placed(row, cx))
    }

    /// Changing the name of another program's session: nothing while that program has
    /// not said which session it is in, because a name could not be kept for it.
    pub(super) fn name_elsewhere(
        &self,
        id: impl Into<gpui_kit::ElementId>,
        agent: &Agent,
        spot: Spot,
        title: &str,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        agent.name_key()?;
        Some(self.name_button(id, Named::Elsewhere(agent.id.clone()), spot, title, cx))
    }
}

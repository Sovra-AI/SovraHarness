//! Team page: the user's AI helpers. Each card is the person. Opening it is
//! how you chat, switch them on or off, edit, remove, or add them to a group.
//!
//! The roster lives in [`sovra_core::WorkspaceState::team`] (the shell folds
//! `Event::Teams`); this view owns only its form and asks the runtime to change
//! members through `Command::Teams`.

use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Selectable as _, Sizable as _,
    button::ButtonVariants as _,
    h_flex,
    input::{Input, InputState, Textarea, TextareaState},
    switch::Switch,
    v_flex,
};
use gpui_kit::{
    AnyElement, AppContext as _, Context, Entity, FontWeight, HighlightStyle,
    InteractiveElement as _, IntoElement, ParentElement as _, Render,
    StatefulInteractiveElement as _, Styled as _, StyledText, TestSupportExt as _, WeakEntity,
    Window, div,
};
use sovra_core::Command;
use sovra_core::group::{GroupCommand, GroupId, ShareOffer};
use sovra_core::teams::{TeamCommand, TeamMember, TeamRoom, helper_templates, member_id_for};

use crate::RuntimeClient;
use crate::design::{self, FitsPane as _, SovraStyled as _, Surface, TextRole};
use crate::shell::Shell;

/// Opens chat for this team. A room is its own conversation. A member only
/// pre-fills `@handle`. Neither means "ask every helper in this chat".
pub(crate) struct AskTeam {
    pub(crate) member: Option<String>,
    pub(crate) room: Option<TeamRoom>,
}

pub(crate) struct TeamView {
    shell: WeakEntity<Shell>,
    /// The helper whose card is open. Actions live here, not on the card.
    opened: Option<String>,
    /// The member being edited; `builtin`/`id` are kept from it on save.
    editing: Option<TeamMember>,
    adding: bool,
    error: Option<String>,
    /// Helpers chosen for the next group chat. The lead joins on their own.
    picked: Vec<String>,
    group_hint: Option<String>,
    /// The helper whose Remove was clicked once; a second click removes it.
    confirm_remove: Option<String>,
    /// "Restore original" was clicked once; a second click restores.
    confirm_reset: bool,
    /// The form holds changes and the person asked to leave it once.
    confirm_discard: bool,
    /// The helper sent to be saved; the form stays until the answer arrives.
    saving: Option<String>,
    /// The helper being shared with the group, until the group answers.
    sharing: Option<String>,
    /// What came of the last share, shown on that helper's card.
    share_notice: Option<(String, String)>,
    name: Entity<InputState>,
    icon: Entity<InputState>,
    role: Entity<InputState>,
    tagline: Entity<InputState>,
    instructions: Entity<TextareaState>,
}

impl gpui_kit::EventEmitter<AskTeam> for TeamView {}

impl TeamView {
    pub(crate) fn new(
        shell: WeakEntity<Shell>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = |placeholder: &'static str, window: &mut Window, cx: &mut Context<Self>| {
            cx.new(|cx| InputState::new(window, cx).placeholder(placeholder))
        };
        Self {
            shell,
            opened: None,
            editing: None,
            adding: false,
            error: None,
            picked: Vec::new(),
            group_hint: None,
            confirm_remove: None,
            confirm_reset: false,
            confirm_discard: false,
            saving: None,
            sharing: None,
            share_notice: None,
            name: input("e.g. Grace", window, cx),
            icon: input("One emoji, e.g. 🌻", window, cx),
            role: input("e.g. Garden expert", window, cx),
            tagline: input("e.g. Knows which plants grow best and when", window, cx),
            instructions: cx.new(|cx| {
                TextareaState::new(window, cx)
                    .placeholder("In your own words, how should this helper answer?")
                    .auto_grow(3, 8)
            }),
        }
    }

    fn members(&self, cx: &Context<Self>) -> Vec<TeamMember> {
        self.shell
            .upgrade()
            .map(|shell| shell.read(cx).workspace().team.members.clone())
            .unwrap_or_default()
    }

    /// Helpers removed since the app started, which can still be put back.
    fn removed(&self, cx: &Context<Self>) -> Vec<TeamMember> {
        self.shell
            .upgrade()
            .map(|shell| shell.read(cx).workspace().team.removed.clone())
            .unwrap_or_default()
    }

    /// Everyone a new helper's handle must differ from: a helper that can
    /// still be put back keeps its handle, so a new one must not take it.
    fn taken(&self, cx: &Context<Self>) -> Vec<TeamMember> {
        let mut taken = self.members(cx);
        taken.extend(self.removed(cx));
        taken
    }

    fn send(command: TeamCommand, cx: &mut Context<Self>) {
        let _ = cx.global::<RuntimeClient>().0.send(Command::Teams(command));
    }

    fn edit(&mut self, member: TeamMember, window: &mut Window, cx: &mut Context<Self>) {
        for (input, value) in [
            (&self.name, &member.name),
            (&self.icon, &member.icon),
            (&self.role, &member.role),
            (&self.tagline, &member.tagline),
        ] {
            input.update(cx, |input, cx| input.set_value(value.clone(), window, cx));
        }
        self.instructions.update(cx, |input, cx| {
            input.set_value(member.instructions.clone(), window, cx);
        });
        if !member.id.is_empty() {
            self.opened = Some(member.id.clone());
        }
        self.editing = Some(member);
        self.adding = false;
        self.error = None;
        self.saving = None;
        self.clear_confirmations();
        cx.notify();
    }

    fn clear_confirmations(&mut self) {
        self.confirm_remove = None;
        self.confirm_reset = false;
        self.confirm_discard = false;
    }

    /// Whether the open form differs from the helper it was opened for.
    fn form_changed(&self, cx: &Context<Self>) -> bool {
        let Some(member) = &self.editing else {
            return false;
        };
        [
            (&self.name, &member.name),
            (&self.icon, &member.icon),
            (&self.role, &member.role),
            (&self.tagline, &member.tagline),
        ]
        .into_iter()
        .any(|(input, saved)| input.read(cx).value().trim() != saved.trim())
            || self.instructions.read(cx).value().trim() != member.instructions.trim()
    }

    /// Leaving a changed form asks twice: the first request only marks it and
    /// returns `false`; the second (or an unchanged form) lets it close.
    fn may_leave_form(&mut self, cx: &mut Context<Self>) -> bool {
        if self.confirm_discard || !self.form_changed(cx) {
            self.confirm_discard = false;
            return true;
        }
        self.confirm_discard = true;
        cx.notify();
        false
    }

    fn close_form(&mut self) {
        self.editing = None;
        self.error = None;
        self.saving = None;
        self.clear_confirmations();
    }

    /// The runtime's answer to a save: the form closes only once the helper is
    /// really saved, and stays with its text when the save was refused.
    pub(crate) fn team_event(
        &mut self,
        event: &sovra_core::teams::TeamEvent,
        cx: &mut Context<Self>,
    ) {
        use sovra_core::teams::TeamEvent;
        match event {
            TeamEvent::MemberSaved(member)
                if self.saving.as_deref() == Some(member.id.as_str()) =>
            {
                self.close_form();
            }
            TeamEvent::Error(message) if self.saving.take().is_some() => {
                self.error = Some(message.clone());
            }
            TeamEvent::MemberRemoved { id } => {
                self.picked.retain(|picked| picked != id);
                if self.opened.as_deref() == Some(id.as_str()) {
                    self.opened = None;
                }
            }
            TeamEvent::Loaded { .. } | TeamEvent::MemberSaved(_) | TeamEvent::Error(_) => {}
        }
        cx.notify();
    }

    /// The group's answer to "Share with my group".
    pub(crate) fn group_event(
        &mut self,
        event: &sovra_core::group::GroupEvent,
        cx: &mut Context<Self>,
    ) {
        use sovra_core::group::GroupEvent;
        let notice = match event {
            GroupEvent::Shared { group_name, .. } => format!("Shared with {group_name}."),
            GroupEvent::Problem(problem) => problem.message().to_owned(),
            _ => return,
        };
        if let Some(id) = self.sharing.take() {
            self.share_notice = Some((id, notice));
            cx.notify();
        }
    }

    fn share(
        &mut self,
        id: &str,
        template: sovra_core::group::Template,
        group: GroupId,
        cx: &mut Context<Self>,
    ) {
        if self.sharing.is_some() {
            return;
        }
        let share = GroupCommand::ShareTemplate {
            template,
            with: None,
            space: None,
            request_id: None,
        };
        let sent = (cx.global::<RuntimeClient>().0).send(Command::Group(GroupCommand::In {
            group,
            command: Box::new(share),
        }));
        if sent.is_ok() {
            self.sharing = Some(id.to_owned());
            self.share_notice = None;
        } else {
            self.share_notice = Some((
                id.to_owned(),
                "Sovra could not share this helper. Try again.".into(),
            ));
        }
        cx.notify();
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        let Some(mut member) = self.editing.clone() else {
            return;
        };
        let read = |input: &Entity<InputState>, cx: &Context<Self>| {
            input.read(cx).value().trim().to_owned()
        };
        member.name = read(&self.name, cx);
        if member.name.is_empty() {
            self.error = Some("Give your helper a name.".into());
            cx.notify();
            return;
        }
        member.icon = icon_from(&read(&self.icon, cx));
        if member.icon.is_empty() {
            "🙂".clone_into(&mut member.icon);
        }
        member.role = read(&self.role, cx);
        member.tagline = read(&self.tagline, cx);
        self.instructions
            .read(cx)
            .value()
            .trim()
            .clone_into(&mut member.instructions);
        if member.id.is_empty() {
            member.id = member_id_for(&member.name, &self.taken(cx));
        }
        let id = member.id.clone();
        if cx
            .global::<RuntimeClient>()
            .0
            .send(Command::Teams(TeamCommand::SaveMember(member)))
            .is_ok()
        {
            self.saving = Some(id);
            self.error = None;
        } else {
            self.error =
                Some("Sovra could not start saving. Your helper is still here; try again.".into());
        }
        self.clear_confirmations();
        cx.notify();
    }

    fn add_from(&mut self, template: TeamMember, window: &mut Window, cx: &mut Context<Self>) {
        let members = self.taken(cx);
        let mut member = template;
        member.id = if members.iter().any(|m| m.id == member.id) {
            member_id_for(&member.name, &members)
        } else {
            member.id
        };
        self.edit(member, window, cx);
    }
}

impl Render for TeamView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let offer = (self.shell.upgrade()).map_or(ShareOffer::Nothing, |shell| {
            shell.read(cx).groups(cx).share_offer()
        });
        let t = design::tokens(cx);
        let members = self.members(cx);
        let project = self.shell.upgrade().is_some_and(|shell| {
            shell.read(cx).workspace().active_tab == sovra_core::NavTab::Projects
        });
        let mut page = v_flex()
            .w_full()
            .min_w_0()
            .max_w(t.layout.page_width)
            .mx_auto()
            .gap(t.space.large)
            .child(self.header(cx));
        if project && self.editing.is_none() {
            page = page.child(self.add_section(&members, cx));
        }
        if let Some(member) = &self.editing {
            page = page.child(self.form(member, cx));
        }
        let mut details = self.opened_details(&members, offer, cx);
        if !project {
            page = page.children(details.take());
        }
        let mut cards = h_flex()
            .id("team-members")
            .test_support()
            .w_full()
            .flex_wrap()
            .gap(t.space.medium);
        for (index, member) in members.iter().enumerate() {
            let opened = self.opened.as_deref() == Some(member.id.as_str());
            cards = cards.child(member_card(member, index, opened, cx));
            // The list beside a chat is one long column. Above it they would
            // open out of sight of whoever pressed a card further down.
            if opened {
                cards = cards.children(details.take());
            }
        }
        page = page.child(cards);
        page = page.children(self.removed_section(cx));
        page = page.child(how_it_works(cx));
        if project {
            return page.into_any_element();
        }
        page = page.child(self.add_section(&members, cx));
        v_flex()
            .id("sovra-team-view")
            .test_support()
            .role(gpui_kit::Role::ScrollView)
            .aria_label("Team")
            .size_full()
            .min_w_0()
            .min_h_0()
            .overflow_y_scroll()
            .p(t.space.large)
            .child(page)
            .into_any_element()
    }
}

impl TeamView {
    /// What there is to know about the helper that is open.
    fn opened_details(
        &self,
        members: &[TeamMember],
        offer: ShareOffer,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if self.editing.is_some() {
            return None;
        }
        let id = self.opened.as_deref()?;
        let (index, member) = (members.iter().enumerate()).find(|(_, member)| member.id == id)?;
        let share_state = if self.sharing.as_deref() == Some(id) {
            ShareState::Sharing
        } else if let Some((_, notice)) = self.share_notice.as_ref().filter(|(of, _)| of == id) {
            ShareState::Told(notice.clone())
        } else {
            ShareState::Idle
        };
        let details = opened_helper(
            member,
            index,
            offer,
            self.picked.iter().any(|picked| picked == id),
            self.confirm_remove.as_deref() == Some(id),
            share_state,
            cx,
        );
        Some(details.into_any_element())
    }

    /// The runtime's last refusal, unless the open form is already showing it.
    fn roster_error(&self, cx: &Context<Self>) -> Option<String> {
        let error = self
            .shell
            .upgrade()
            .and_then(|shell| shell.read(cx).workspace().team.error.clone())?;
        (self.error.as_deref() != Some(error.as_str())).then_some(error)
    }

    /// Helpers removed since the app started, each with a way back. Nothing a
    /// person wrote for a helper is lost to one slip.
    fn removed_section(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let removed = self.removed(cx);
        if removed.is_empty() {
            return None;
        }
        let t = design::tokens(cx);
        Some(
            v_flex()
                .id("team-removed")
                .test_support()
                .w_full()
                .gap(t.space.small)
                .children(removed.into_iter().enumerate().map(|(index, member)| {
                    let line = format!("You removed {}.", member.name);
                    h_flex()
                        .w_full()
                        .flex_wrap()
                        .items_center()
                        .gap(t.space.small)
                        .child(
                            div()
                                .id(("team-removed-line", index))
                                .test_support()
                                .aria_label(line.clone())
                                .min_w_0()
                                .sovra_text(TextRole::Caption, cx)
                                .text_color(t.text_secondary)
                                .child(line),
                        )
                        .child(
                            design::button(("team-member-restore", index), "Put back", cx)
                                .small()
                                .flex_shrink_0()
                                .accessibility_label(format!(
                                    "Put {} back on your team",
                                    member.name
                                ))
                                .on_click(cx.listener(move |_, _, _, cx| {
                                    Self::send(TeamCommand::SaveMember(member.clone()), cx);
                                })),
                        )
                })),
        )
    }

    fn header(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = design::tokens(cx);
        let intro = "A group of AI helpers, each good at something different. A question can ask one helper or several, and the same helper can answer two parts at once.";
        v_flex()
            .w_full()
            .gap(t.space.small)
            .child(
                h_flex()
                    .w_full()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(t.space.small)
                    .child(
                        design::page_header("Your team", intro, cx)
                            .id("team-page-intro")
                            .test_support()
                            .aria_label(intro)
                            .prefer_width(t.layout.card_min_width),
                    )
                    .child(
                        design::button("team-start-group", "Start a group chat", cx)
                            .flex_shrink_0()
                            .on_click(cx.listener(|view, _, _, cx| {
                                // A helper removed or switched off since it was
                                // picked cannot join (and cannot be un-picked).
                                let members = view.members(cx);
                                view.picked.retain(|id| {
                                    members
                                        .iter()
                                        .any(|m| m.id == *id && m.active && !m.conductor)
                                });
                                if view.picked.len() < 2 {
                                    view.group_hint = Some("Pick at least two helpers.".into());
                                    cx.notify();
                                    return;
                                }
                                let room = TeamRoom::group(view.picked.clone());
                                view.picked.clear();
                                view.group_hint = None;
                                cx.emit(AskTeam {
                                    member: None,
                                    room: Some(room),
                                });
                            })),
                    )
                    .child(
                        design::primary_button("team-ask", "Ask my team", cx)
                            .flex_shrink_0()
                            .accessibility_label("Ask my team a question in Chat")
                            .on_click(cx.listener(|_, _, _, cx| {
                                cx.emit(AskTeam {
                                    member: None,
                                    room: None,
                                });
                            })),
                    ),
            )
            .children(self.roster_error(cx).map(|message| {
                div()
                    .id("team-error")
                    .test_support()
                    .aria_label(message.clone())
                    .sovra_text(TextRole::Caption, cx)
                    .text_color(cx.theme().danger)
                    .child(message)
            }))
            .children(self.group_hint.clone().map(|hint| {
                div()
                    .id("team-group-hint")
                    .test_support()
                    .aria_label(hint.clone())
                    .sovra_text(TextRole::Caption, cx)
                    .text_color(cx.theme().danger)
                    .child(hint)
            }))
    }

    fn form(&self, member: &TeamMember, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = design::tokens(cx);
        let field = |label: &'static str, child: AnyElement, cx: &Context<Self>| {
            v_flex()
                .gap(t.space.compact)
                .min_w_0()
                .child(
                    div()
                        .sovra_text(TextRole::Caption, cx)
                        .text_color(t.text_secondary)
                        .child(label),
                )
                .child(child)
        };
        let title = if member.name.is_empty() {
            "New helper".to_owned()
        } else {
            format!("Edit {}", member.name)
        };
        let reset = member.builtin.then(|| {
            let id = member.id.clone();
            design::button(
                "team-form-reset",
                if self.confirm_reset {
                    "Click again to restore"
                } else {
                    "Restore original"
                },
                cx,
            )
            .ghost()
            .on_click(cx.listener(move |view, _, _, cx| {
                if view.confirm_reset {
                    Self::send(TeamCommand::ResetMember { id: id.clone() }, cx);
                    view.close_form();
                } else {
                    view.clear_confirmations();
                    view.confirm_reset = true;
                }
                cx.notify();
            }))
        });
        v_flex()
            .id("team-member-form")
            .test_support()
            .w_full()
            .max_w(t.layout.reading_width)
            .gap(t.space.medium)
            .p(t.space.medium)
            .sovra_surface(Surface::Elevated, cx)
            .child(div().sovra_text(TextRole::SectionTitle, cx).child(title))
            .child(
                h_flex()
                    .w_full()
                    .flex_wrap()
                    .gap(t.space.medium)
                    .child(
                        div().flex_1().min_w(t.layout.filter_width).child(field(
                            "Name",
                            Input::new(&self.name)
                                .aria_label("Helper name")
                                .into_any_element(),
                            cx,
                        )),
                    )
                    .child(
                        div().w(t.layout.filter_width).child(field(
                            "Picture (one emoji)",
                            Input::new(&self.icon)
                                .aria_label("Helper emoji")
                                .into_any_element(),
                            cx,
                        )),
                    ),
            )
            .child(field(
                "What they do",
                Input::new(&self.role)
                    .aria_label("What this helper does")
                    .into_any_element(),
                cx,
            ))
            .child(field(
                "One line about them",
                Input::new(&self.tagline)
                    .aria_label("One line about this helper")
                    .into_any_element(),
                cx,
            ))
            .child(field(
                "How they answer",
                Textarea::new(&self.instructions)
                    .aria_label("How this helper answers")
                    .into_any_element(),
                cx,
            ))
            .children(self.error.clone().map(|error| {
                div()
                    .id("team-form-error")
                    .test_support()
                    .role(gpui_kit::Role::Alert)
                    .aria_label(error.clone())
                    .sovra_text(TextRole::Caption, cx)
                    .text_color(cx.theme().danger)
                    .child(error)
            }))
            .child(
                h_flex()
                    .flex_wrap()
                    .gap(t.space.small)
                    .child(
                        design::primary_button(
                            "team-form-save",
                            if self.saving.is_some() {
                                "Saving…"
                            } else {
                                "Save helper"
                            },
                            cx,
                        )
                        .disabled(self.saving.is_some())
                        .on_click(cx.listener(|view, _, _, cx| view.save(cx))),
                    )
                    .child(
                        design::button(
                            "team-form-cancel",
                            if self.confirm_discard {
                                "Click again to discard changes"
                            } else {
                                "Cancel"
                            },
                            cx,
                        )
                        .on_click(cx.listener(|view, _, _, cx| {
                            if view.may_leave_form(cx) {
                                view.close_form();
                                cx.notify();
                            }
                        })),
                    )
                    .children(reset),
            )
    }

    fn add_section(
        &self,
        members: &[TeamMember],
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let t = design::tokens(cx);
        // Only built while the ideas are showing.
        let templates: Vec<TeamMember> = if self.adding {
            helper_templates()
                .into_iter()
                .filter(|template| !members.iter().any(|m| m.name == template.name))
                .collect()
        } else {
            Vec::new()
        };
        let mut section = v_flex()
            .id("team-add")
            .test_support()
            .w_full()
            .gap(t.space.medium)
            .child(
                h_flex()
                    .w_full()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(t.space.small)
                    .child(
                        div()
                            .sovra_text(TextRole::SectionTitle, cx)
                            .child("Add a helper"),
                    )
                    .child(
                        design::button(
                            "team-add-toggle",
                            if self.adding {
                                "Hide ideas"
                            } else {
                                "Add a helper"
                            },
                            cx,
                        )
                        .on_click(cx.listener(|view, _, _, cx| {
                            view.adding = !view.adding;
                            cx.notify();
                        })),
                    ),
            );
        if self.adding {
            section = section.child(
                h_flex()
                    .w_full()
                    .flex_wrap()
                    .gap(t.space.medium)
                    .children(templates.into_iter().enumerate().map(|(index, template)| {
                        let pick = template.clone();
                        let description = if template.tagline.trim().is_empty() {
                            template.personality_line()
                        } else {
                            template.tagline.as_str()
                        };
                        let template_label =
                            format!("{}, {}. {}", template.name, template.role, description);
                        card_shell(("team-template", index), Surface::Matte, cx)
                            .test_support()
                            .child(
                                div()
                                    .id(("team-template-text", index))
                                    .test_support()
                                    .role(gpui_kit::Role::Note)
                                    .aria_label(template_label)
                                    .w_full()
                                    .min_w_0()
                                    .child(member_identity(&template, cx)),
                            )
                            .child(
                                design::button(("team-template-add", index), "Add to my team", cx)
                                    .on_click(cx.listener(move |view, _, window, cx| {
                                        view.add_from(pick.clone(), window, cx);
                                    })),
                            )
                    }))
                    .child(
                        card_shell("team-template-blank", Surface::Matte, cx)
                            .test_support()
                            .child(
                                v_flex()
                                    .id("team-template-blank-text")
                                    .test_support()
                                    .role(gpui_kit::Role::Note)
                                    .aria_label(
                                        "Make your own. Describe a helper in your own words.",
                                    )
                                    .gap(t.space.small)
                                    .child(
                                        div()
                                            .sovra_text(TextRole::SectionTitle, cx)
                                            .child("Make your own"),
                                    )
                                    .child(
                                        div()
                                            .sovra_text(TextRole::Body, cx)
                                            .text_color(t.text_secondary)
                                            .child("Describe a helper in your own words."),
                                    ),
                            )
                            .child(design::button("team-template-new", "Start", cx).on_click(
                                cx.listener(|view, _, window, cx| {
                                    view.add_from(
                                        TeamMember {
                                            id: String::new(),
                                            name: String::new(),
                                            icon: "🙂".into(),
                                            role: String::new(),
                                            tagline: String::new(),
                                            instructions: String::new(),
                                            expertise: Vec::new(),
                                            conductor: false,
                                            active: true,
                                            builtin: false,
                                            personality: None,
                                        },
                                        window,
                                        cx,
                                    );
                                }),
                            )),
                    ),
            );
        }
        section
    }
}

fn how_it_works(cx: &mut Context<TeamView>) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let step = |n: &'static str, text: &'static str, cx: &Context<TeamView>| {
        h_flex()
            .prefer_width(t.layout.card_min_width)
            .gap(t.space.small)
            .items_center()
            .p(t.space.small)
            .sovra_surface(Surface::Subtle, cx)
            .child(
                div()
                    .flex_shrink_0()
                    .size(t.layout.icon_medium)
                    .rounded_full()
                    .bg(cx.theme().primary)
                    .text_color(cx.theme().primary_foreground)
                    .flex()
                    .items_center()
                    .justify_center()
                    .sovra_text(TextRole::Caption, cx)
                    .child(n),
            )
            .child(div().min_w_0().sovra_text(TextRole::Body, cx).child(text))
    };
    let steps = [
        ("1", "Pick one helper, or a few for a group."),
        ("2", "A question can ask one helper or several."),
        (
            "3",
            "Ask everyone when you want the whole group. Alex sums up.",
        ),
    ];
    h_flex()
        .id("team-how-it-works")
        .test_support()
        .aria_label(steps.map(|(_, text)| text).join(" "))
        .w_full()
        .flex_wrap()
        .gap(t.space.small)
        .children(steps.map(|(n, text)| step(n, text, cx)))
}

fn card_shell(
    id: impl Into<gpui_kit::ElementId>,
    surface: Surface,
    cx: &Context<TeamView>,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    let t = design::tokens(cx);
    v_flex()
        .id(id)
        .prefer_width(t.layout.card_min_width)
        .max_w(t.layout.card_max_width)
        .gap(t.space.small)
        .p(t.space.medium)
        .sovra_surface(surface, cx)
}

fn member_identity(member: &TeamMember, cx: &Context<TeamView>) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    h_flex()
        .w_full()
        .min_w_0()
        .gap(t.space.small)
        .items_center()
        .child(crate::chat_view::member_avatar(
            &member.icon,
            t.layout.logo_medium,
            cx,
        ))
        .child(
            v_flex()
                .min_w_0()
                .child(
                    div()
                        .sovra_text(TextRole::SectionTitle, cx)
                        .text_ellipsis()
                        .child(member.name.clone()),
                )
                .child(
                    div()
                        .sovra_text(TextRole::Caption, cx)
                        .text_color(t.text_secondary)
                        .child(if member.conductor {
                            format!("{} · leads the team", member.role)
                        } else {
                            member.role.clone()
                        }),
                ),
        )
}

fn member_card(
    member: &TeamMember,
    index: usize,
    open: bool,
    cx: &mut Context<TeamView>,
) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let id = member.id.clone();
    let line = member.personality_line().to_owned();
    card_shell(
        ("team-member", index),
        if open {
            Surface::Elevated
        } else {
            Surface::Matte
        },
        cx,
    )
    .test_support()
    .role(gpui_kit::Role::Button)
    .cursor_pointer()
    .aria_label(format!("{}, {}, {line}", member.name, member.role))
    .opacity(if member.active {
        1.
    } else {
        t.chat.action_idle_opacity
    })
    .on_click(cx.listener(move |view, _, _, cx| {
        // A form with changes is kept until the person asks twice.
        if !view.may_leave_form(cx) {
            return;
        }
        view.close_form();
        view.opened = Some(id.clone());
        cx.notify();
    }))
    .child(member_identity(member, cx))
    .child(
        div()
            .id(("team-member-line", index))
            .test_support()
            .min_w_0()
            .sovra_text(TextRole::Body, cx)
            .text_color(t.text_secondary)
            .child(line),
    )
}

/// Where "Share with my group" stands for the open helper.
enum ShareState {
    Idle,
    Sharing,
    Told(String),
}

fn opened_helper(
    member: &TeamMember,
    index: usize,
    offer: ShareOffer,
    picked: bool,
    confirm_remove: bool,
    share_state: ShareState,
    cx: &mut Context<TeamView>,
) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let focus = member.focus_line();
    let steps_back = member.defer_line();
    let summary = format!(
        "{name}, {role}. What they focus on: {focus}. Where they step back: {steps_back}.",
        name = member.name,
        role = member.role,
    );
    // Built-in helpers come with Sovra, so only the person's own are worth sharing.
    let share = (offer != ShareOffer::Nothing && !member.builtin).then(|| {
        let template = sovra_core::group::Template::Helper {
            name: member.name.clone(),
            icon: member.icon.clone(),
            role: member.role.clone(),
            tagline: member.tagline.clone(),
            instructions: member.instructions.clone(),
            expertise: member.expertise.clone(),
            personality: member.personality.clone(),
        };
        let id = member.id.clone();
        let sheet_label = member.name.clone();
        let sheet_template = template.clone();
        let sharing = matches!(share_state, ShareState::Sharing);
        let one_press = match offer {
            ShareOffer::OnePress(group) => Some(
                design::button(
                    ("team-member-share", index),
                    if sharing {
                        "Sharing…"
                    } else {
                        "Share with my group"
                    },
                    cx,
                )
                .ghost()
                .small()
                .disabled(sharing)
                .on_click(cx.listener(move |view, _, _, cx| {
                    view.share(&id, template.clone(), group, cx);
                })),
            ),
            ShareOffer::Choose | ShareOffer::Nothing => None,
        };
        h_flex()
            .flex_wrap()
            .gap(t.space.hair)
            .children(one_press)
            .child(
                design::button(("team-member-share-sheet", index), "Share…", cx)
                    .ghost()
                    .small()
                    .disabled(sharing)
                    .accessibility_label(
                        "Choose group, circle, or person to share this helper with",
                    )
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if let Some(shell) = view.shell.upgrade() {
                            let item = crate::group_share_sheet::ShareItem::Template {
                                label: sheet_label.clone(),
                                template: sheet_template.clone(),
                            };
                            shell.update(cx, |shell, cx| {
                                shell.open_share_sheet(item, window, cx);
                            });
                        }
                    })),
            )
    });
    let share_notice = match share_state {
        ShareState::Told(notice) => Some(
            div()
                .id(("team-member-share-notice", index))
                .test_support()
                .aria_label(notice.clone())
                .sovra_text(TextRole::Caption, cx)
                .text_color(t.text_secondary)
                .child(notice),
        ),
        ShareState::Idle | ShareState::Sharing => None,
    };
    let toggled = member.clone();
    let edited = member.clone();
    let asked = member.id.clone();
    let chat_id = member.id.clone();
    let pick_id = member.id.clone();
    let remove = (!member.builtin).then(|| {
        let id = member.id.clone();
        design::button(
            ("team-member-remove", index),
            if confirm_remove {
                "Click again to remove"
            } else {
                "Remove"
            },
            cx,
        )
        .ghost()
        .small()
        .on_click(cx.listener(move |view, _, _, cx| {
            if view.confirm_remove.as_deref() == Some(id.as_str()) {
                view.confirm_remove = None;
                TeamView::send(TeamCommand::RemoveMember { id: id.clone() }, cx);
            } else {
                view.confirm_remove = Some(id.clone());
            }
            cx.notify();
        }))
    });
    v_flex()
        .id("team-member-open")
        .test_support()
        .w_full()
        .max_w(t.layout.reading_width)
        .min_w_0()
        .gap(t.space.small)
        .p(t.space.medium)
        .sovra_surface(Surface::Elevated, cx)
        .aria_label(summary)
        .child(member_identity(member, cx))
        .child(
            div()
                .id("team-member-focus")
                .test_support()
                .min_w_0()
                .sovra_text(TextRole::Body, cx)
                .child(format!("What they focus on: {focus}")),
        )
        .child(
            div()
                .id("team-member-defer")
                .test_support()
                .min_w_0()
                .sovra_text(TextRole::Body, cx)
                .text_color(t.text_secondary)
                .child(format!("Where they step back: {steps_back}")),
        )
        .child(
            Switch::new(("team-member-active", index))
                .checked(member.active)
                .label(if member.active {
                    "On the team"
                } else {
                    "Taking a break"
                })
                .on_click(cx.listener(move |_, checked: &bool, _, cx| {
                    let mut member = toggled.clone();
                    member.active = *checked;
                    TeamView::send(TeamCommand::SaveMember(member), cx);
                })),
        )
        .child(
            h_flex()
                .flex_wrap()
                .gap(t.space.compact)
                .children(member.active.then(|| {
                    let chat_with = chat_id.clone();
                    design::button(
                        ("team-member-chat", index),
                        format!("Chat with {}", member.name),
                        cx,
                    )
                    .small()
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.emit(AskTeam {
                            member: None,
                            room: Some(TeamRoom::direct(chat_with.clone())),
                        });
                    }))
                }))
                .children((member.active && !member.conductor).then(|| {
                    let id = pick_id.clone();
                    design::button(
                        ("team-member-pick", index),
                        if picked {
                            "In this group"
                        } else {
                            "Add to group"
                        },
                        cx,
                    )
                    .small()
                    .selected(picked)
                    .toggled(picked)
                    .on_click(cx.listener(move |view, _, _, cx| {
                        if view.picked.iter().any(|picked| picked == &id) {
                            view.picked.retain(|picked| picked != &id);
                        } else {
                            view.picked.push(id.clone());
                        }
                        view.group_hint = None;
                        cx.notify();
                    }))
                }))
                .children(member.active.then(|| {
                    design::button(
                        ("team-member-ask", index),
                        format!("Ask {}", member.name),
                        cx,
                    )
                    .small()
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.emit(AskTeam {
                            member: Some(asked.clone()),
                            room: None,
                        });
                    }))
                }))
                .child(
                    design::button(("team-member-edit", index), "Edit", cx)
                        .small()
                        .ghost()
                        .on_click(cx.listener(move |view, _, window, cx| {
                            view.edit(edited.clone(), window, cx);
                        })),
                )
                .children(share)
                .children(remove),
        )
        .children(share_notice)
}

/// A helper's picture from what was typed: the first whole emoji, plus any more
/// that fit in four characters. Counting characters alone cut a family or flag
/// emoji (several joined characters) in the middle.
fn icon_from(text: &str) -> String {
    const LIMIT: usize = 4;
    let joins_previous = |c: char| {
        matches!(
            c,
            '\u{200D}' | '\u{FE0E}' | '\u{FE0F}' | '\u{20E3}' | '\u{1F3FB}'..='\u{1F3FF}'
                | '\u{E0020}'..='\u{E007F}'
        )
    };
    let flag_letter = |c: char| ('\u{1F1E6}'..='\u{1F1FF}').contains(&c);
    let mut icon = String::new();
    let mut taken = 0;
    let mut chars = text.chars().peekable();
    while let Some(first) = chars.next() {
        let mut cluster = String::from(first);
        if flag_letter(first)
            && let Some(second) = chars.next_if(|c| flag_letter(*c))
        {
            cluster.push(second);
        }
        while let Some(joiner) = chars.next_if(|c| joins_previous(*c)) {
            cluster.push(joiner);
            // What follows a joiner belongs to the same picture.
            if joiner == '\u{200D}'
                && let Some(joined) = chars.next()
            {
                cluster.push(joined);
            }
        }
        let size = cluster.chars().count();
        if taken > 0 && taken + size > LIMIT {
            break;
        }
        icon.push_str(&cluster);
        taken += size;
        if taken >= LIMIT {
            break;
        }
    }
    icon
}

/// In the chat box: opens a new helper chat and leaves this conversation alone.
/// When helpers are already in this chat, the same button returns it to Sovra.
pub(crate) fn composer_team_button(
    shell: &Shell,
    cx: &mut Context<Shell>,
) -> impl IntoElement + use<> {
    let team = shell.state.room.is_team_chat();
    let button = design::menu_row(
        "composer-team-mode",
        Some(gpui_kit::assets::IconName::Users),
        if team {
            "Only Sovra in this chat"
        } else {
            "New chat with helpers"
        },
        cx,
    )
    .selected(team)
    .accessibility_label(if team {
        "Helpers are in this chat. Click so only Sovra answers"
    } else {
        "Start a new chat with my helpers"
    })
    .tooltip(if team {
        "Helpers answer this chat · click for Sovra only"
    } else {
        "New chat with my helpers"
    })
    .on_click(cx.listener(|shell, _, window, cx| {
        shell.chat.composer_options_open = false;
        if shell.state.room.is_team_chat() {
            shell.state.set_room(TeamRoom::ordinary());
        } else if shell.workspace().chat_project().is_some() {
            shell.project_agents(cx);
            return;
        } else {
            shell.state.open_distinct_room(TeamRoom::all_helpers());
            shell.select_tab(sovra_core::NavTab::Chat, cx);
        }
        shell.return_to_message_box(window, cx);
        shell.refresh(cx);
    }));
    if team {
        button
            .bg(cx.theme().primary)
            .text_color(cx.theme().primary_foreground)
    } else {
        button.ghost()
    }
}

/// Shown above the chat box while the team is on, so it is never a surprise.
/// While a team turn runs, it becomes the live board instead: replies stream
/// into the chat above, which scrolls the in-chat board out of view.
pub(crate) fn composer_team_note(shell: &Shell, cx: &mut Context<Shell>) -> Option<AnyElement> {
    if let Some((board, _)) = crate::research_view::live_research_board(shell) {
        return Some(crate::research_view::render_docked(board, cx).into_any_element());
    }
    if let Some(activity) = live_team_activity(shell) {
        return Some(
            crate::agui_widgets::render_docked_team_board(activity, cx).into_any_element(),
        );
    }
    let blurb = sovra_core::teams::room_blurb(&shell.state.room, &shell.state.team.members)?;
    let t = design::tokens(cx);
    let ask_everyone = shell.state.room.is_group().then(|| {
        Switch::new("composer-ask-everyone")
            .checked(shell.state.room.ask_everyone())
            .label("Ask everyone")
            .on_click(cx.listener(|shell, checked: &bool, _, cx| {
                shell.state.set_ask_everyone(*checked);
                shell.refresh(cx);
            }))
    });
    let named = crate::chat_view::recipient(&shell.state)
        .filter(|name| !name.is_empty() && blurb.starts_with(name.as_str()))
        .map(|name| {
            (
                0..name.len(),
                HighlightStyle {
                    color: Some(t.text_secondary),
                    font_weight: Some(FontWeight::SEMIBOLD),
                    ..HighlightStyle::default()
                },
            )
        });
    Some(
        h_flex()
            .id("composer-team-note")
            .test_support()
            .aria_label(blurb.clone())
            .w_full()
            .min_w_0()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(t.space.compact)
            // The drawing's heading row: small quiet words with the name of
            // who answers in semibold.
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .sovra_text(TextRole::Caption, cx)
                    .text_color(cx.theme().muted_foreground)
                    .child(StyledText::new(blurb).with_highlights(named)),
            )
            .children(ask_everyone)
            .child(
                design::button("composer-team-off", "Ask Sovra only", cx)
                    .xsmall()
                    .ghost()
                    .on_click(cx.listener(|shell, _, _, cx| {
                        shell.state.set_room(TeamRoom::ordinary());
                        shell.refresh(cx);
                    })),
            )
            .into_any_element(),
    )
}

/// The team card of the turn that is still running in this conversation.
///
/// Only the running turn is looked at (the replies after the person's last
/// message): a board left unfinished by an earlier turn that failed or was
/// stopped must not dock over later answers.
fn live_team_activity(shell: &Shell) -> Option<&sovra_core::teams::TeamActivity> {
    if !shell.state.is_generating {
        return None;
    }
    shell
        .state
        .messages
        .iter()
        .rev()
        .take_while(|message| message.role != sovra_core::MessageRole::User)
        .find_map(|message| {
            message.widgets.iter().find_map(|widget| match widget {
                sovra_core::AgUiWidget::TeamActivity(activity) if !activity.finished => {
                    Some(activity)
                }
                _ => None,
            })
        })
}

#[cfg(test)]
mod tests {
    use super::icon_from;

    #[test]
    fn a_helper_picture_is_never_cut_inside_an_emoji() {
        let family = "👨\u{200D}👩\u{200D}👧\u{200D}👦";
        assert_eq!(icon_from(family), family);
        assert_eq!(icon_from(&format!("{family} and more")), family);
        assert_eq!(icon_from("🇦🇪🇫🇷🇩🇪"), "🇦🇪🇫🇷");
        assert_eq!(icon_from("👋🏽👋🏽👋🏽"), "👋🏽👋🏽");
        assert_eq!(icon_from("❤\u{FE0F}"), "❤\u{FE0F}");
        assert_eq!(icon_from("🌻"), "🌻");
        assert_eq!(icon_from("abcdef"), "abcd");
        assert_eq!(icon_from(""), "");
    }
}

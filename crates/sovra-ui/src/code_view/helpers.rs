//! Who can do the work: Sovra's own helper and every other one Sovra knows, each
//! ready, needing sign-in or not on this computer, with the one button that makes it
//! ready. The same Sign in button stands over an agent whose helper turned its
//! request away because nobody is signed in.

use super::*;
use sovra_core::code::engine::{
    CodeEngine, EngineSignIn, HelperAction, HelperRow, HelperState, helper_sign_in,
    sign_in_terminal, sign_in_terminal_engine,
};

pub(super) const ANTIGRAVITY_PERMISSIONS: &str = "Use trusted folders only. Antigravity can edit files and run commands without asking, even with Ask first.";

/// The first number of the sign-in terminals' control names; agents' panes use
/// lower ones ([`console::pane_mark`]).
const SIGN_IN_MARK: usize = 9_000;

/// Where a sign-in is shown.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Shown {
    /// In New agent's list, whose row has the button already.
    List,
    /// Over the agents, with its own button.
    Strip,
}

impl Shown {
    fn slug(self) -> &'static str {
        match self {
            Self::List => "list",
            Self::Strip => "strip",
        }
    }
}

impl CodeView {
    /// Every helper as it stands on this computer; `None` until Sovra has looked.
    pub(super) fn helper_rows(&self, cx: &App) -> Option<Vec<HelperRow>> {
        self.shell
            .upgrade()
            .and_then(|shell| shell.read(cx).state.code.helpers(cfg!(windows)))
    }

    /// Asks which helpers are here and signed in. Sent when the list comes into
    /// view, never on every frame: it starts each helper's program for a moment.
    pub(super) fn look_for_helpers(&mut self, cx: &mut Context<Self>) {
        self.dispatch(CodeCommand::CheckEngines, cx);
    }

    fn sign_in_of(&self, engine: &str, cx: &App) -> Option<EngineSignIn> {
        let shell = self.shell.upgrade()?;
        shell
            .read(cx)
            .state
            .code
            .engine_sign_ins
            .get(engine)
            .cloned()
    }

    fn install_of(&self, engine: &str, cx: &App) -> Option<EngineInstall> {
        let shell = self.shell.upgrade()?;
        shell
            .read(cx)
            .state
            .code
            .engine_installs
            .get(engine)
            .cloned()
    }

    /// Opens the helper's own sign-in, because the person pressed **Sign in**.
    pub(crate) fn sign_in_helper(&mut self, engine: &'static CodeEngine, cx: &mut Context<Self>) {
        if crate::remote_control_view::is_remote_input(cx) {
            // A sign-in opens a browser or a terminal on the computer: a phone can
            // neither see it nor finish it.
            self.notice = Some(format!(
                "Sign in to {} from the computer itself.",
                engine.name
            ));
            cx.notify();
            return;
        }
        let (cols, rows) = self.provider_size();
        Self::focus_provider_console(sign_in_terminal(engine.id), cx);
        self.dispatch(
            CodeCommand::SignInEngine {
                engine: engine.id.to_owned(),
                cols,
                rows,
            },
            cx,
        );
    }

    /// `/coding-helper sign in Claude`: opens that helper's sign-in where an agent
    /// is started. Returns whether the words asked for a sign-in at all. `helpers`
    /// is the list as it stands, passed in because chat calls this while it holds
    /// the app's state.
    pub(crate) fn sign_in_by_words(
        &mut self,
        arguments: &str,
        helpers: Option<Vec<HelperRow>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(engine) = helper_sign_in(arguments) else {
            return false;
        };
        self.show_new_agent(window, cx);
        self.choose_new_agent_helper(engine.id);
        let row = helpers.and_then(|rows| rows.into_iter().find(|row| row.id == Some(engine.id)));
        match row.map(|row| row.state) {
            Some(HelperState::NotInstalled) => {
                self.notice = Some(format!(
                    "{0} is not on this computer yet. Press {1} first, then Sign in.",
                    engine.name,
                    row.and_then(|row| row.action)
                        .unwrap_or(HelperAction::SetUp)
                        .accessible_label(engine.name)
                ));
            }
            // Asked for by name: the helper itself says whether anyone is signed in,
            // which a row that reads Ready may not know yet.
            Some(HelperState::NeedsSignIn | HelperState::Ready) | None => {
                self.sign_in_helper(engine, cx);
            }
        }
        cx.notify();
        true
    }

    pub(super) fn helper_action(
        &mut self,
        engine: &'static CodeEngine,
        action: HelperAction,
        cx: &mut Context<Self>,
    ) {
        match action {
            HelperAction::Install => self.install_helper(engine.id, cx),
            HelperAction::SetUp => {
                let id = engine.id;
                let _ = self
                    .shell
                    .update(cx, |shell, cx| shell.set_up_helper(id, cx));
            }
            HelperAction::SignIn => self.sign_in_helper(engine, cx),
        }
    }

    /// A sign-in that ended leaves no terminal behind.
    pub(super) fn sign_in_changed(
        &mut self,
        engine: &str,
        sign_in: Option<&EngineSignIn>,
        state: &CodeState,
        cx: &mut Context<Self>,
    ) {
        let terminal = sign_in_terminal(engine);
        if !matches!(sign_in, Some(EngineSignIn::Terminal { .. }))
            && sign_in_terminal_engine(&terminal).is_some()
            && state.consoles.contains_key(&terminal)
        {
            self.close_provider_console(&terminal, cx);
        }
    }

    /// "Who does the work": every helper, how it stands, and its one button.
    pub(super) fn helper_list(
        &mut self,
        chosen: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let looked = self.helper_rows(cx);
        let rows = looked.clone().unwrap_or_else(|| {
            // Sovra's own helper needs nothing looked for.
            sovra_core::code::engine::helper_rows(&[], |_| false, cfg!(windows))
                .into_iter()
                .take(1)
                .collect()
        });
        let mut who = h_flex()
            .id("code-new-agent-who")
            .test_support()
            .role(Role::RadioGroup)
            .aria_label("Who does the work")
            .w_full()
            .min_w_0()
            .flex_wrap()
            .items_center()
            .gap_x(t.space.large)
            .gap_y(t.space.compact);
        let mut notes = Vec::new();
        for row in &rows {
            let slug = row.id.unwrap_or(BUILT_IN_HELPER);
            let engine = row.id.and_then(sovra_core::code::engine::engine);
            let current = chosen == slug;
            let install = engine.and_then(|engine| self.install_of(engine.id, cx));
            let sign_in = engine.and_then(|engine| self.sign_in_of(engine.id, cx));
            let mut item = h_flex()
                .id(gpui_kit::SharedString::from(format!(
                    "code-new-agent-helper-{slug}"
                )))
                .test_support()
                .role(Role::Group)
                .aria_label(format!("{}: {}", row.name, row.state.label()))
                .min_w_0()
                .flex_wrap()
                .items_center()
                .gap(t.space.compact)
                .child(
                    design::button(format!("code-new-agent-who-{slug}"), row.name, cx)
                        .selected(current)
                        .toggled(current)
                        .accessibility_label(format!(
                            "{}, {}. {}",
                            row.name,
                            row.state.label(),
                            row.summary
                        ))
                        .tooltip(row.summary)
                        .on_click(cx.listener(move |view, _, _, cx| {
                            view.choose_new_agent_helper(slug);
                            cx.notify();
                        })),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .sovra_text(TextRole::Caption, cx)
                        .text_color(if row.state == HelperState::Ready {
                            t.text_secondary
                        } else {
                            cx.theme().warning
                        })
                        .child(row.state.label()),
                );
            if let (Some(engine), Some(action)) = (engine, row.action) {
                // A sign-in Sovra cannot open by itself is walked through in chat.
                let action = match (&sign_in, action) {
                    (Some(EngineSignIn::Walkthrough), HelperAction::SignIn) => HelperAction::SetUp,
                    _ => action,
                };
                let installing = matches!(install, Some(EngineInstall::Installing));
                let busy = installing || sign_in.as_ref().is_some_and(EngineSignIn::busy);
                let label = match (&install, &sign_in) {
                    (Some(EngineInstall::Installing), _) => "Installing…",
                    (Some(EngineInstall::Failed(_)), _)
                        if row.state == HelperState::NotInstalled =>
                    {
                        "Try again"
                    }
                    (_, Some(EngineSignIn::Working | EngineSignIn::Terminal { .. })) => {
                        "Signing in…"
                    }
                    _ => action.label(),
                };
                item = item.child(
                    design::primary_button(
                        format!("code-new-agent-helper-action-{slug}"),
                        label,
                        cx,
                    )
                    .small()
                    .accessibility_label(action.accessible_label(row.name))
                    .disabled(busy)
                    .on_click(cx.listener(move |view, _, _, cx| {
                        // What is being made ready is what the person wants to use.
                        view.choose_new_agent_helper(slug);
                        view.helper_action(engine, action, cx);
                    })),
                );
            }
            who = who.child(item);
            let Some(engine) = engine else {
                continue;
            };
            let words = match (&install, row.state) {
                (Some(EngineInstall::Installing), _) => Some(format!(
                    "Installing {} with its own installer. This takes about a minute.",
                    engine.name
                )),
                (Some(EngineInstall::Failed(why)), HelperState::NotInstalled) => {
                    Some(format!("{} couldn't be installed: {why}", engine.name))
                }
                (_, HelperState::NotInstalled) if engine.id == "antigravity" && current =>
                    Some("Set up opens Google’s Antigravity CLI guide. After installing it, reopen New session.".to_owned()),
                (_, HelperState::Ready | HelperState::NeedsSignIn) if engine.id == "antigravity" && current =>
                    Some(ANTIGRAVITY_PERMISSIONS.to_owned()),
                _ => None,
            };
            if let Some(words) = words {
                notes.push(
                    agents::caption(words.clone(), cx)
                        .id(gpui_kit::SharedString::from(format!(
                            "code-new-agent-helper-note-{slug}"
                        )))
                        .test_support()
                        .role(Role::Status)
                        .aria_label(words)
                        .into_any_element(),
                );
            }
            if row.state == HelperState::NeedsSignIn
                && let Some(sign_in) = sign_in.filter(|sign_in| *sign_in != EngineSignIn::Needed)
            {
                notes.push(self.sign_in_panel(engine, &sign_in, Shown::List, window, cx));
            }
        }
        v_flex()
            .w_full()
            .min_w_0()
            .gap(t.space.compact)
            .child(
                div()
                    .sovra_text(TextRole::Caption, cx)
                    .text_color(t.text_secondary)
                    .child("Who does the work"),
            )
            .child(who)
            .children(looked.is_none().then(|| {
                let words = "Looking for other helpers on this computer…";
                agents::caption(words, cx)
                    .id("code-new-agent-who-looking")
                    .test_support()
                    .role(Role::Status)
                    .aria_label(words)
            }))
            .children(notes)
            .into_any_element()
    }

    /// Where one helper's sign-in stands: one plain line, its terminal while its
    /// own steps run there, and the button for what comes next.
    fn sign_in_panel(
        &mut self,
        engine: &'static CodeEngine,
        sign_in: &EngineSignIn,
        shown: Shown,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let place = shown.slug();
        let id = engine.id;
        let words = sign_in.words(engine);
        let failed = matches!(sign_in, EngineSignIn::Failed(_));
        let mut actions = h_flex()
            .flex_shrink_0()
            .flex_wrap()
            .items_center()
            .gap(t.space.small);
        let mut any = false;
        if shown == Shown::Strip {
            let action = match sign_in {
                EngineSignIn::Needed | EngineSignIn::Failed(_) => Some(HelperAction::SignIn),
                EngineSignIn::Walkthrough => Some(HelperAction::SetUp),
                EngineSignIn::Working | EngineSignIn::Terminal { .. } => None,
            };
            if let Some(action) = action {
                any = true;
                actions = actions.child(
                    design::primary_button(format!("code-sign-in-{id}"), action.label(), cx)
                        .small()
                        .accessibility_label(action.accessible_label(engine.name))
                        .on_click(cx.listener(move |view, _, _, cx| {
                            view.helper_action(engine, action, cx);
                        })),
                );
            }
        }
        if matches!(sign_in, EngineSignIn::Working) {
            // The helper waits for its own page in the browser, which the person
            // may have closed: they can always stop the waiting themselves.
            any = true;
            actions = actions.child(
                design::button(format!("code-sign-in-stop-{id}"), "Stop signing in", cx)
                    .small()
                    .ghost()
                    .accessibility_label(format!("Stop signing in to {}", engine.name))
                    .tooltip("Stops waiting. You can press Sign in again afterwards.")
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.dispatch(
                            CodeCommand::CancelSignIn {
                                engine: id.to_owned(),
                            },
                            cx,
                        );
                    })),
            );
        }
        let terminal = matches!(sign_in, EngineSignIn::Terminal { .. });
        if terminal {
            any = true;
            actions = actions.child(
                design::button(format!("code-sign-in-close-{id}"), "Close", cx)
                    .small()
                    .ghost()
                    .accessibility_label(format!("Close {}'s sign-in", engine.name))
                    .tooltip(
                        "Stops the sign-in. Sovra then asks the helper whether you are signed in.",
                    )
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.close_provider_console(&sign_in_terminal(id), cx);
                    })),
            );
        }
        let mut panel = v_flex()
            .id(gpui_kit::SharedString::from(format!(
                "code-sign-in-{place}-{id}"
            )))
            .test_support()
            .role(Role::Group)
            .aria_label(format!("Signing in to {}", engine.name))
            .w_full()
            .min_w_0()
            .gap(t.space.compact)
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .flex_wrap()
                    .items_center()
                    .gap(t.space.small)
                    .child(
                        div()
                            .id(gpui_kit::SharedString::from(format!(
                                "code-sign-in-words-{id}"
                            )))
                            .test_support()
                            .role(if failed { Role::Alert } else { Role::Status })
                            .aria_label(words.clone())
                            .flex_1()
                            .flex_basis(t.layout.card_min_width)
                            .min_w_0()
                            .whitespace_normal()
                            .sovra_text(TextRole::Caption, cx)
                            .text_color(if failed {
                                cx.theme().danger
                            } else {
                                t.text_secondary
                            })
                            .child(words),
                    )
                    .children(any.then_some(actions)),
            );
        if terminal {
            let mark = SIGN_IN_MARK + ENGINES.iter().position(|known| known.id == id).unwrap_or(0);
            panel = panel.children(self.provider_console(&sign_in_terminal(id), mark, window, cx));
        }
        panel.into_any_element()
    }

    /// Over an open agent: the Sign in button for its helper when that helper
    /// turned a request away because nobody is signed in, and the sign-in while it
    /// runs.
    pub(super) fn sign_in_strips(
        &mut self,
        active: Option<&CodeSessionSummary>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let t = design::tokens(cx);
        let Some(shell) = self.shell.upgrade() else {
            return Vec::new();
        };
        if !matches!(self.page, Page::Session | Page::Cockpit) {
            return Vec::new();
        }
        let waiting: Vec<(&'static CodeEngine, EngineSignIn)> = {
            let code = &shell.read(cx).state.code;
            active
                .and_then(|open| open.engine.as_deref())
                .and_then(sovra_core::code::engine::engine)
                .and_then(|engine| Some((engine, code.engine_sign_ins.get(engine.id)?.clone())))
                .into_iter()
                .collect()
        };
        waiting
            .into_iter()
            .map(|(engine, sign_in)| {
                let panel = self.sign_in_panel(engine, &sign_in, Shown::Strip, window, cx);
                div()
                    .w_full()
                    .min_w_0()
                    .flex_shrink_0()
                    .p(t.space.small)
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(panel)
                    .into_any_element()
            })
            .collect()
    }
}

//! The Cockpit from the keyboard: one letter for each answer of the card, and for
//! moving between the sessions that wait.
//!
//! Everywhere else in Code a shortcut is a chord, because a letter must never be
//! taken out of a message. Here letters are safe for three reasons that hold
//! together: they are bound in a context that is set on one group only, the
//! card's own (or the calm screen's); no text box stands inside that group; and
//! each of them acts only while that group itself has the keyboard, not a
//! button in it and not a box beside it. Enter is not bound: on a button it
//! presses that button, as everywhere.

use super::*;
use sovra_core::code::CodeAnswer;
use sovra_core::code::cockpit::CopyState;
use sovra_core::code::plain;
use sovra_core::code::question::QuestionReply;

/// The context the letters are bound in.
const CARD_KEYS: &str = "CodeCockpitCard";

gpui_kit::actions!(
    code_cockpit,
    [
        CockpitAllow,
        CockpitAlwaysAllow,
        CockpitDeny,
        CockpitInstead,
        CockpitChoice1,
        CockpitChoice2,
        CockpitChoice3,
        CockpitChoice4,
        CockpitChoice5,
        CockpitChoice6,
        CockpitChoice7,
        CockpitChoice8,
        CockpitChoice9,
        CockpitNext,
        CockpitPrevious,
        CockpitWrite,
        CockpitBack,
        CockpitAll,
        CockpitNew,
        CockpitSave,
        CockpitBringIn
    ]
);

/// Binds the Cockpit's letters. Called once, with Code's own shortcuts.
pub(in crate::code_view) fn bind(cx: &mut App) {
    let card = Some(CARD_KEYS);
    cx.bind_keys([
        KeyBinding::new("a", CockpitAllow, card),
        KeyBinding::new("shift-a", CockpitAlwaysAllow, card),
        KeyBinding::new("d", CockpitDeny, card),
        KeyBinding::new("i", CockpitInstead, card),
        KeyBinding::new("1", CockpitChoice1, card),
        KeyBinding::new("2", CockpitChoice2, card),
        KeyBinding::new("3", CockpitChoice3, card),
        KeyBinding::new("4", CockpitChoice4, card),
        KeyBinding::new("5", CockpitChoice5, card),
        KeyBinding::new("6", CockpitChoice6, card),
        KeyBinding::new("7", CockpitChoice7, card),
        KeyBinding::new("8", CockpitChoice8, card),
        KeyBinding::new("9", CockpitChoice9, card),
        KeyBinding::new("j", CockpitNext, card),
        KeyBinding::new("k", CockpitPrevious, card),
        KeyBinding::new("r", CockpitWrite, card),
        KeyBinding::new("z", CockpitBack, card),
        KeyBinding::new("e", CockpitAll, card),
        KeyBinding::new("n", CockpitNew, card),
        KeyBinding::new("s", CockpitSave, card),
        KeyBinding::new("b", CockpitBringIn, card),
    ]);
}

/// What a letter asks for.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Key {
    Allow,
    AlwaysAllow,
    Deny,
    Instead,
    /// The choice with this number, from 1.
    Choice(usize),
    Next,
    Previous,
    Write,
    Back,
    All,
    New,
    Save,
    BringIn,
}

/// A letter and what it does, as a wide page names it under itself.
type Hint = (&'static str, &'static str);

/// The letters that move between sessions: they work on every card that takes
/// letters at all.
const MOVES: [Hint; 4] = [
    ("J K", "next and previous"),
    ("R", "reply"),
    ("N", "new session"),
    ("Z", "cancel or go back"),
];

/// The same on the screen with no session in front, where J and K go to what
/// waits and R to the line that starts a session.
const CALM: [Hint; 4] = [
    ("J K", "show what waits"),
    ("R", "write what to start"),
    ("N", "new session"),
    ("Z", "cancel or go back"),
];

/// The letters that do something on what is in front (`None` for the screen
/// with no session in front), in the order they are used. Only those: a letter
/// named on a card that has no such answer would be a promise not kept. Empty
/// for a card that takes no letters at all.
fn hints(card: Option<&Card>) -> Vec<Hint> {
    let answers: &[Hint] = match card {
        None => return CALM.to_vec(),
        Some(Card::Approve { .. }) => &[("A", "allow"), ("D", "deny")],
        Some(Card::Ask { simple: true, .. }) => &[("1-9", "pick an answer")],
        // Its card holds a text box, so no letter is taken there.
        Some(Card::Ask { simple: false, .. }) => return Vec::new(),
        Some(Card::Ready {
            copy: CopyState::ToBringIn,
            ..
        }) => &[("S", "save changes"), ("B", "bring into project")],
        Some(Card::Ready {
            copy: CopyState::ProjectFolder | CopyState::BroughtIn,
            ..
        }) => &[("S", "save changes")],
        Some(
            Card::Interrupted { .. }
            | Card::Stuck { .. }
            | Card::Working { .. }
            | Card::Idle { .. }
            | Card::Sending { .. }
            | Card::Sent,
        ) => &[],
    };
    answers.iter().chain(&MOVES).copied().collect()
}

impl CodeView {
    /// Makes `group` the one that takes the Cockpit's letters while it has the
    /// keyboard itself. Nothing a person types into may stand inside it.
    /// `letters` is false for a card that holds a text box (a question with
    /// several parts): that one is only where the keyboard rests.
    pub(super) fn cockpit_keyed(
        &self,
        group: gpui_kit::Div,
        letters: bool,
        cx: &mut Context<Self>,
    ) -> gpui_kit::Div {
        let t = design::tokens(cx);
        let ring = cx.theme().ring;
        let group = group
            .rounded(t.radius.small)
            .border_1()
            .border_color(design::unseen())
            .track_focus(&self.cockpit.card_focus)
            .focus(move |style| style.border_color(ring));
        if !letters {
            return group;
        }
        let on = |key: Key| {
            move |view: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
                view.cockpit_key(key, window, cx);
            }
        };
        macro_rules! keys {
            ($group:expr, $($action:ty => $key:expr),+ $(,)?) => {
                $group$(.on_action(cx.listener(move |view, _: &$action, window, cx| {
                    on($key)(view, window, cx);
                })))+
            };
        }
        keys!(
            group.key_context(CARD_KEYS),
            CockpitAllow => Key::Allow,
            CockpitAlwaysAllow => Key::AlwaysAllow,
            CockpitDeny => Key::Deny,
            CockpitInstead => Key::Instead,
            CockpitChoice1 => Key::Choice(1),
            CockpitChoice2 => Key::Choice(2),
            CockpitChoice3 => Key::Choice(3),
            CockpitChoice4 => Key::Choice(4),
            CockpitChoice5 => Key::Choice(5),
            CockpitChoice6 => Key::Choice(6),
            CockpitChoice7 => Key::Choice(7),
            CockpitChoice8 => Key::Choice(8),
            CockpitChoice9 => Key::Choice(9),
            CockpitNext => Key::Next,
            CockpitPrevious => Key::Previous,
            CockpitWrite => Key::Write,
            CockpitBack => Key::Back,
            CockpitAll => Key::All,
            CockpitNew => Key::New,
            CockpitSave => Key::Save,
            CockpitBringIn => Key::BringIn,
        )
    }

    /// One of the Cockpit's letters was pressed.
    fn cockpit_key(&mut self, key: Key, window: &mut Window, cx: &mut Context<Self>) {
        // Only with the keyboard on the group itself. On a button inside it, or
        // anywhere else, the key is not the Cockpit's and goes on its way.
        if !self.cockpit.card_focus.is_focused(window) {
            cx.propagate();
            return;
        }
        match key {
            Key::Next => self.cockpit_step(true, window, cx),
            Key::Previous => self.cockpit_step(false, window, cx),
            Key::Write => {
                self.cockpit.mode = BoxMode::Message;
                self.cockpit_focus_box(window, cx);
                cx.notify();
            }
            // Taking back is wanted most in the moment after an answer.
            Key::Back => self.cockpit_feed(Input::Cancel, window, cx),
            Key::All => self.cockpit_show(None, window, cx),
            Key::New => self.show_new_agent(window, cx),
            Key::Allow
            | Key::AlwaysAllow
            | Key::Deny
            | Key::Instead
            | Key::Choice(_)
            | Key::Save
            | Key::BringIn => self.cockpit_answer_key(key, window, cx),
        }
    }

    /// The card of the session in front as it stands now, with the session's id
    /// and name. Asked when a key is pressed, so a key never acts on what the
    /// card showed a frame ago.
    fn cockpit_card_now(&self, cx: &App) -> Option<(String, String, Card)> {
        let id = self.cockpit_front()?;
        let shell = self.shell.upgrade()?;
        let code = &shell.read(cx).state.code;
        let cards = here(code);
        let card = cards.iter().find(|card| card.id == id)?;
        let shown = rules::card(
            card,
            code.questions.get(&id),
            self.cockpit.state.hold.as_ref(),
            &self.cockpit.state.dealt_with(&cards),
        );
        Some((id, rules::name(card), shown))
    }

    /// A letter that answers the card: it does what the button it names does,
    /// and nothing on a card that has no such button.
    fn cockpit_answer_key(&mut self, key: Key, window: &mut Window, cx: &mut Context<Self>) {
        let Some((session_id, name, card)) = self.cockpit_card_now(cx) else {
            return;
        };
        let allow = |call_id: &str, choice: plain::Choice, answer: CodeAnswer| Decision {
            session_id: session_id.clone(),
            call_id: Some(call_id.to_owned()),
            commands: vec![CodeCommand::Answer {
                session_id: session_id.clone(),
                call_id: call_id.to_owned(),
                answer,
            }],
            label: format!("{} for {name}", choice.label),
            draft: None,
            origin: Origin::Card,
            stay: false,
        };
        let decision = match (key, &card) {
            (Key::Allow, Card::Approve { call_id, .. }) => {
                allow(call_id, plain::ALLOW_ONCE, CodeAnswer::Allow)
            }
            (Key::AlwaysAllow, Card::Approve { call_id, .. }) => {
                allow(call_id, plain::ALWAYS_ALLOW, CodeAnswer::AllowAlways)
            }
            (Key::Deny, Card::Approve { call_id, .. }) => {
                allow(call_id, plain::DENY, CodeAnswer::Decline)
            }
            (Key::Instead, Card::Approve { call_id, .. }) => {
                self.cockpit_to_box(
                    BoxMode::Instead {
                        call_id: call_id.clone(),
                    },
                    window,
                    cx,
                );
                return;
            }
            (
                Key::Choice(number),
                Card::Ask {
                    call_id,
                    questions,
                    simple: true,
                    ..
                },
            ) => {
                let option = questions
                    .first()
                    .and_then(|question| question.options.get(number.saturating_sub(1)));
                let Some(option) = option else {
                    return;
                };
                Decision {
                    session_id: session_id.clone(),
                    call_id: Some(call_id.clone()),
                    commands: vec![CodeCommand::AnswerQuestion {
                        session_id: session_id.clone(),
                        call_id: call_id.clone(),
                        reply: QuestionReply::Answered(vec![vec![option.label.clone()]]),
                    }],
                    label: format!("Answer “{}” for {name}", option.label),
                    draft: None,
                    origin: Origin::Card,
                    stay: false,
                }
            }
            (Key::Save, Card::Ready { .. }) => {
                self.cockpit_save(&session_id, Origin::Card, window, cx);
                return;
            }
            (
                Key::BringIn,
                Card::Ready {
                    copy: CopyState::ToBringIn,
                    ..
                },
            ) => {
                // It only asks: the work goes in when the question is answered.
                if !self.cockpit_too_soon(cx) {
                    self.ask_to_bring(session_id, cx);
                }
                return;
            }
            // A letter for a button this card does not have does nothing.
            _ => return,
        };
        self.cockpit_decide(decision, window, cx);
    }

    /// The letters that work on what is in front, named under a page wide
    /// enough to spare the line. `None` where no letter works.
    pub(super) fn cockpit_key_hints(card: Option<&Card>, cx: &App) -> Option<AnyElement> {
        let t = design::tokens(cx);
        let hints = hints(card);
        if hints.is_empty() {
            return None;
        }
        let says = hints
            .iter()
            .map(|(key, does)| format!("{key} {does}"))
            .collect::<Vec<_>>()
            .join(", ");
        let on = if card.is_some() {
            "the card"
        } else {
            "the list of sessions"
        };
        Some(
            h_flex()
                .id("code-cockpit-keys")
                .test_support()
                .role(Role::Note)
                .aria_label(format!("Keys, with the keyboard on {on}: {says}"))
                .w_full()
                .min_w_0()
                .flex_shrink_0()
                .flex_wrap()
                .items_center()
                .gap_x(t.space.medium)
                .gap_y(t.space.hair)
                .px(t.space.medium)
                .py(t.space.hair)
                .border_t_1()
                .border_color(cx.theme().border)
                .sovra_surface(Surface::Chrome, cx)
                .sovra_text(TextRole::Caption, cx)
                .text_color(t.text_secondary)
                .children(hints.into_iter().map(|(key, does)| {
                    h_flex()
                        .flex_shrink_0()
                        .items_center()
                        .gap(t.space.hair)
                        .child(
                            div()
                                .px(t.space.hair)
                                .rounded(t.radius.small)
                                .bg(t.subtle)
                                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                .child(key),
                        )
                        .child(does)
                }))
                .into_any_element(),
        )
    }
}

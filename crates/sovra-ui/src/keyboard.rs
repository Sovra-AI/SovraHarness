//! Where the keyboard goes when what had it is gone, such as a button that has
//! done its work.
//!
//! With the keyboard nowhere, the Tab key does nothing at all until a click. So the
//! area around what is gone takes it, and never a button beside it: a person who
//! presses Enter twice would set that one off as well. The next Tab goes on from
//! the place where the button was.

use gpui_kit::base::input::{InputBaseState, InputModeKind};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    App, Context, Entity, FocusHandle, Focusable as _, KeyDownEvent, KeystrokeEvent, MouseButton,
    Role, StatefulInteractiveElement, Subscription, Window,
};

use crate::shell::Shell;

#[cfg(test)]
mod tests;

/// Held by the shell for the window it is in.
pub(crate) struct KeyboardPlace {
    /// What the Tab key went through at the last press of a key that can take a
    /// control away, in its order.
    order: Vec<FocusHandle>,
    /// Set while the keyboard waits in an area for the next Tab.
    waits: Option<Waits>,
    /// Whether the last thing the person pressed was a key that presses a button, and not
    /// the mouse, Escape or a shortcut. GPUI counts a mouse that only moved as well, and a
    /// hand often lies on it.
    by_key: bool,
    enter: Enter,
    _listeners: [Subscription; 3],
}

/// The Enter key. Held a little long it comes again and again, and on some systems
/// nothing tells that from a second press but that it was not let go in between.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Enter {
    Up,
    Down,
    /// Still down after it put words into the message box, such as a line of the menu
    /// under `/`. Nobody has read them yet, so it does not send them as well.
    PutWords,
}

/// The keyboard is in an area because a control in it is gone.
struct Waits {
    around: FocusHandle,
    before: Vec<FocusHandle>,
    after: Vec<FocusHandle>,
}

impl KeyboardPlace {
    /// Listens in `window`. A page that knows a better place for its own controls
    /// listens later, and so has the last word.
    pub(crate) fn new(window: &mut Window, cx: &mut Context<Shell>) -> Self {
        let mine = window.window_handle();
        let shell = cx.weak_entity();
        let keys = cx.intercept_keystrokes(move |event, window, cx| {
            if window.window_handle() == mine {
                shell
                    .update(cx, |shell, cx| {
                        shell.keyboard.before_key(event, window, cx);
                    })
                    .ok();
            }
        });
        let lost = cx.on_focus_lost(window, |shell, window, cx| {
            let whole = shell.focus_handle();
            shell.keyboard.lost(whole, window, cx);
        });
        // A key let go in another window is not heard of here.
        let away = cx.observe_window_activation(window, |shell, _, _| {
            shell.keyboard.enter = Enter::Up;
        });
        Self {
            order: Vec::new(),
            waits: None,
            by_key: false,
            enter: Enter::Up,
            _listeners: [keys, lost, away],
        }
    }

    /// The person pressed the mouse. The shell says so for the whole window.
    pub(crate) fn mouse_pressed(&mut self) {
        self.by_key = false;
    }

    /// Whether what happens now comes from Enter or Space. The person may press it twice.
    pub(crate) fn by_key(&self) -> bool {
        self.by_key
    }

    /// The person let go of a key. The shell says so for the whole window.
    pub(crate) fn key_let_go(&mut self) {
        self.enter = Enter::Up;
    }

    /// Enter put words into the message box. Pressed again it may send them, and held it
    /// may not.
    pub(crate) fn enter_put_words(&mut self) {
        if self.enter == Enter::Down {
            self.enter = Enter::PutWords;
        }
    }

    /// Whether this is still the press of Enter that put the words there.
    pub(crate) fn enter_is_held(&self) -> bool {
        self.enter == Enter::PutWords
    }

    fn before_key(&mut self, event: &KeystrokeEvent, window: &mut Window, cx: &mut App) {
        self.by_key = matches!(event.keystroke.key.as_str(), "enter" | "space");
        if event.keystroke.key != "enter" {
            self.enter = Enter::Up;
        } else if self.enter == Enter::Up {
            self.enter = Enter::Down;
        }
        // The second key of a shortcut is no Tab and no Enter.
        if window.has_pending_keystrokes() {
            return;
        }
        let held = &event.keystroke.modifiers;
        match event.keystroke.key.as_str() {
            "tab" if !(held.control || held.alt || held.platform || held.function) => {
                if let Some(waits) = self.waits.take() {
                    waits.go_on(held.shift, window, cx);
                }
            }
            "enter" if !held.modified() => {}
            // A space in a sentence that is being written takes nothing away.
            "space"
                if !held.modified()
                    && !event.context_stack.iter().any(|one| one.contains("Input")) => {}
            _ => return,
        }
        self.order = tab_order(window, cx);
    }

    fn lost(&mut self, whole: FocusHandle, window: &mut Window, cx: &mut App) {
        let gone = window.focused(cx);
        let mut around = window
            .focus_lost_restore_target(cx)
            .unwrap_or_else(|| whole.clone());
        around.focus(window, cx);
        if around.tab_stop {
            // A control itself, such as a row with buttons in it. What holds the
            // keyboard in a dialog is an area as well, and it is not left.
            around = gpui_kit::base::active_focus_trap(window, cx).unwrap_or(whole);
            around.focus(window, cx);
        }
        let waited = self.waits.take();
        let at = self.order.iter().position(|one| Some(one) == gone.as_ref());
        self.waits = match (at, waited) {
            (Some(at), _) => Some(Waits {
                around,
                before: self.order[..at].to_vec(),
                after: self.order[at + 1..].to_vec(),
            }),
            // Now the area is gone as well, and the place is still the same.
            (None, Some(waited)) if Some(&waited.around) == gone.as_ref() => {
                Some(Waits { around, ..waited })
            }
            (None, _) => None,
        };
    }
}

impl Waits {
    /// Puts the keyboard beside the place, so that the key itself goes to it. What
    /// has come there in the meantime is the next one.
    fn go_on(self, back: bool, window: &mut Window, cx: &mut App) {
        if !self.around.is_focused(window) {
            return;
        }
        let still_there = |one: &&FocusHandle| self.around.contains(one, window);
        let before = self.before.iter().rev().find(still_there);
        let after = self.after.iter().find(still_there);
        if !back {
            // With nothing before it, the area itself is what comes before.
            if let Some(before) = before {
                before.focus(window, cx);
            }
        } else if let Some(after) = after {
            after.focus(window, cx);
        } else if let Some(before) = before {
            before.focus(window, cx);
            cx.stop_propagation();
        }
    }
}

/// Makes `area` the place for the keyboard when `input`, the box in it, is no safe one: it has
/// words, and Enter does something with them. `place` is no tab stop, and Tab goes on from it to
/// the box. So does a press beside the words, and a letter: a person who types on is heard. Up
/// and down go there too, and count there, because a list that is open over the box is worked
/// from it.
///
/// `name` is what a screen reader says. Give it only while the area has the keyboard: the box has
/// a name already, and a phone reads every name on the page.
pub(crate) fn around_box<A, M>(
    area: A,
    place: &FocusHandle,
    name: Option<&'static str>,
    input: &Entity<InputBaseState<M>>,
) -> A
where
    A: StatefulInteractiveElement + FluentBuilder,
    M: InputModeKind,
{
    let (place, pressed, typed) = (place.clone(), input.clone(), input.clone());
    let arrow = |key: &KeyDownEvent| {
        matches!(key.keystroke.key.as_str(), "up" | "down") && !key.keystroke.modifiers.modified()
    };
    area.track_focus(&place)
        .when_some(name, |area, name| area.role(Role::Group).aria_label(name))
        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
            pressed.read(cx).focus_handle(cx).focus(window, cx);
            window.prevent_default();
        })
        .on_key_down(move |key, window, cx| {
            if !place.is_focused(window) {
                return;
            }
            if arrow(key) {
                typed.read(cx).focus_handle(cx).focus(window, cx);
                cx.stop_propagation();
                let pressed = key.keystroke.clone();
                window.defer(cx, move |window, cx| {
                    window.dispatch_keystroke(pressed, cx);
                });
            } else if let Some(letter) = letter(key) {
                typed.update(cx, |input, cx| {
                    input.focus_handle(cx).focus(window, cx);
                    input.insert(letter.to_owned(), window, cx);
                });
                cx.stop_propagation();
            }
        })
}

/// What a key writes, for the area around a box. Enter and Space press things and may come
/// twice, so there they write nothing.
fn letter(key: &KeyDownEvent) -> Option<&str> {
    let pressed = &key.keystroke;
    let held = &pressed.modifiers;
    if held.control || held.platform || held.function || pressed.key == "space" {
        return None;
    }
    pressed
        .key_char
        .as_deref()
        .filter(|text| !text.is_empty() && !text.chars().any(char::is_control))
}

/// Everything the Tab key goes through in the window now. GPUI has a way to go
/// through it and none to list it. Nothing is drawn meanwhile.
fn tab_order(window: &mut Window, cx: &mut App) -> Vec<FocusHandle> {
    let Some(now) = window.focused(cx) else {
        return Vec::new();
    };
    let mut order: Vec<FocusHandle> = Vec::new();
    window.blur(cx);
    loop {
        window.focus_next(cx);
        match window.focused(cx) {
            Some(next) if !order.contains(&next) => order.push(next),
            Some(_) | None => break,
        }
    }
    now.focus(window, cx);
    order
}

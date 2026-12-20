//! Text boxes that outlive the window they were made in.
//!
//! A text box learns that it gained or lost the keyboard from listeners GPUI keeps
//! with the window the box was made in. They go with that window, and the box has no
//! way to ask for them again: shown in a later window it takes text, but its cursor
//! stays hidden when Tab reaches it and nothing hears its focus and blur events.
//! This keeps a weak list of every text box and makes those listeners again.

use std::collections::HashMap;

use gpui_kit::component::input::{EditorState, InputEvent, InputState, TextareaState};
use gpui_kit::{
    App, BorrowAppContext as _, Context, EntityId, EventEmitter, Focusable, Global, Subscription,
    Window,
};

type Rebind = Box<dyn Fn(&mut Window, &mut App) -> Option<[Subscription; 2]>>;

#[derive(Default)]
struct TextBoxes {
    rebind: HashMap<EntityId, Rebind>,
    /// The listeners of the window shown now, for boxes made in an earlier one.
    held: Vec<Subscription>,
}

impl Global for TextBoxes {}

pub(crate) fn init(cx: &mut App) {
    cx.set_global(TextBoxes::default());
    follow::<InputState>(InputState::focus, cx);
    follow::<TextareaState>(TextareaState::focus, cx);
    follow::<EditorState>(EditorState::focus, cx);
}

/// Remembers every text box of one kind for as long as it lives.
fn follow<T>(start_cursor: fn(&T, &mut Window, &mut Context<T>), cx: &mut App)
where
    T: EventEmitter<InputEvent> + Focusable,
{
    cx.observe_new::<T>(move |_, _, cx| {
        let (id, text_box) = (cx.entity_id(), cx.weak_entity());
        let rebind: Rebind = Box::new(move |window, cx| {
            let text_box = text_box.upgrade()?;
            Some(text_box.update(cx, |state, cx| {
                let handle = state.focus_handle(cx);
                [
                    cx.on_focus(&handle, window, move |state, window, cx| {
                        // It has the keyboard already; this starts its cursor.
                        start_cursor(state, window, cx);
                        cx.emit(InputEvent::Focus);
                    }),
                    cx.on_blur(&handle, window, |_, _, cx| {
                        cx.emit(InputEvent::Blur);
                        cx.notify();
                    }),
                ]
            }))
        });
        cx.update_global::<TextBoxes, _>(|boxes, _| boxes.rebind.insert(id, rebind));
        cx.on_release(move |_, cx| {
            cx.update_global::<TextBoxes, _>(|boxes, _| boxes.rebind.remove(&id));
        })
        .detach();
    })
    .detach();
}

/// Gives the text boxes made in earlier windows their listeners in this one.
pub(crate) fn rebind(window: &mut Window, cx: &mut App) {
    // Taken out while it runs: rebinding reads the app the list lives in.
    let rebind = std::mem::take(&mut cx.global_mut::<TextBoxes>().rebind);
    let held = rebind
        .values()
        .filter_map(|rebind| rebind(window, cx))
        .flatten()
        .collect();
    let boxes = cx.global_mut::<TextBoxes>();
    boxes.rebind.extend(rebind);
    boxes.held = held;
}

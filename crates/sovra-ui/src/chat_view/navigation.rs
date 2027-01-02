//! Pure scroll-navigation math for the conversation transcript.
//!
//! Kept free of GPUI types so edge cases (empty chat, single tall message,
//! multi-segment replies, unloaded history windows, skipped workflow questions)
//! can be unit tested directly.

use sovra_core::ChatMessage;

/// Snapshot of what conversation navigation actions are currently available.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct NavState {
    pub(super) scrollable: bool,
    pub(super) can_scroll_up: bool,
    pub(super) can_scroll_down: bool,
    pub(super) prev_message: Option<usize>,
    pub(super) next_message: Option<usize>,
    pub(super) can_jump_next: bool,
    pub(super) current_position: Option<(usize, usize)>,
}

/// Indices into `messages` that correspond to navigable conversation turns,
/// preserving transcript order and omitting any message where `is_skipped` holds.
pub(super) fn navigable_messages(
    messages: &[ChatMessage],
    is_skipped: impl Fn(&ChatMessage) -> bool,
) -> Vec<usize> {
    messages
        .iter()
        .enumerate()
        .filter_map(|(index, message)| (!is_skipped(message)).then_some(index))
        .collect()
}

/// Target message index for "Previous message".
///
/// When scrolled partway through a message (`!at_message_top`), snaps back to
/// the top of that message first. At the top of a message, steps to the
/// strictly previous navigable message.
pub(super) fn prev_target(
    navigable: &[usize],
    current_msg: Option<usize>,
    at_message_top: bool,
    following_tail: bool,
) -> Option<usize> {
    if navigable.is_empty() {
        return None;
    }
    if let Some(current) = current_msg
        && !at_message_top
    {
        return Some(current);
    }
    if following_tail {
        return match current_msg {
            Some(current) => navigable
                .iter()
                .copied()
                .rev()
                .find(|&idx| idx < current)
                .or_else(|| {
                    if navigable.len() >= 2 && Some(current) == navigable.last().copied() {
                        Some(navigable[navigable.len() - 2])
                    } else {
                        navigable.first().copied().filter(|&first| first != current)
                    }
                }),
            None => {
                if navigable.len() >= 2 {
                    Some(navigable[navigable.len() - 2])
                } else {
                    navigable.first().copied()
                }
            }
        };
    }
    match current_msg {
        Some(current) => navigable.iter().copied().rev().find(|&idx| idx < current),
        None => navigable.last().copied(),
    }
}

/// Target message index for "Next message".
///
/// Returns `None` while following the tail (already at the newest content),
/// or the smallest navigable index strictly after `current_msg`.
pub(super) fn next_target(
    navigable: &[usize],
    current_msg: Option<usize>,
    following_tail: bool,
) -> Option<usize> {
    if following_tail {
        return None;
    }
    let current = current_msg?;
    navigable.iter().copied().find(|&idx| idx > current)
}

/// 1-based `(current, total)` position of `current_msg` inside `navigable`.
pub(super) fn position_of(
    navigable: &[usize],
    current_msg: Option<usize>,
) -> Option<(usize, usize)> {
    let total = navigable.len();
    if total == 0 {
        return None;
    }
    let current = current_msg?;
    let pos = navigable.iter().position(|&idx| idx == current)?;
    Some((pos + 1, total))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn user(id: &str) -> ChatMessage {
        ChatMessage::user(id, id, "")
    }

    fn assistant(id: &str) -> ChatMessage {
        ChatMessage::assistant(id, id, "", Vec::new())
    }

    #[test]
    fn empty_chat_has_no_targets_or_position() {
        let nav = navigable_messages(&[], |_| false);
        assert!(nav.is_empty());
        assert_eq!(prev_target(&nav, None, true, true), None);
        assert_eq!(prev_target(&nav, None, false, false), None);
        assert_eq!(next_target(&nav, None, false), None);
        assert_eq!(next_target(&nav, None, true), None);
        assert_eq!(position_of(&nav, None), None);
    }

    #[test]
    fn single_short_message_at_top_cannot_step_prev_or_next() {
        let messages = vec![user("u0")];
        let nav = navigable_messages(&messages, |_| false);
        assert_eq!(nav, vec![0]);
        assert_eq!(prev_target(&nav, Some(0), true, true), None);
        assert_eq!(prev_target(&nav, Some(0), true, false), None);
        assert_eq!(next_target(&nav, Some(0), true), None);
        assert_eq!(next_target(&nav, Some(0), false), None);
        assert_eq!(position_of(&nav, Some(0)), Some((1, 1)));
    }

    #[test]
    fn single_tall_message_snaps_to_its_top_when_partway_down() {
        let messages = vec![assistant("a0")];
        let nav = navigable_messages(&messages, |_| false);
        assert_eq!(prev_target(&nav, Some(0), false, true), Some(0));
        assert_eq!(prev_target(&nav, Some(0), false, false), Some(0));
        assert_eq!(next_target(&nav, Some(0), true), None);
        assert_eq!(next_target(&nav, Some(0), false), None);
    }

    #[test]
    fn multi_turn_steps_prev_and_next_cleanly() {
        let messages = vec![user("u0"), assistant("a1"), user("u2"), assistant("a3")];
        let nav = navigable_messages(&messages, |_| false);
        assert_eq!(nav, vec![0, 1, 2, 3]);

        // Following tail with message 2 at top of viewport steps to 1.
        assert_eq!(prev_target(&nav, Some(2), true, true), Some(1));
        assert_eq!(next_target(&nav, Some(2), true), None);

        // Following tail with message 3 clipped at top snaps to message 3's top.
        assert_eq!(prev_target(&nav, Some(3), false, true), Some(3));
        // At top of last message while following tail steps to second-to-last.
        assert_eq!(prev_target(&nav, Some(3), true, true), Some(2));

        // Scrolled into history (not following tail).
        assert_eq!(prev_target(&nav, Some(2), true, false), Some(1));
        assert_eq!(next_target(&nav, Some(2), false), Some(3));
        assert_eq!(position_of(&nav, Some(2)), Some((3, 4)));

        assert_eq!(prev_target(&nav, Some(0), true, false), None);
        assert_eq!(next_target(&nav, Some(0), false), Some(1));
        assert_eq!(position_of(&nav, Some(0)), Some((1, 4)));

        assert_eq!(next_target(&nav, Some(3), false), None);
        assert_eq!(prev_target(&nav, None, false, false), Some(3));
        assert_eq!(prev_target(&nav, None, true, true), Some(2));
    }

    #[test]
    fn multi_segment_reply_snaps_to_segment_zero_before_stepping_back() {
        let messages = vec![user("u0"), assistant("a1"), user("u2")];
        let nav = navigable_messages(&messages, |_| false);
        // When top row is segment > 0 of message 1, at_message_top is false.
        assert_eq!(prev_target(&nav, Some(1), false, false), Some(1));
        // Next jumps to message 2, skipping remaining segments of message 1.
        assert_eq!(next_target(&nav, Some(1), false), Some(2));
        // Once at segment 0 top of message 1, prev moves to message 0.
        assert_eq!(prev_target(&nav, Some(1), true, false), Some(0));
    }

    #[test]
    fn unloaded_earlier_messages_remain_valid_prev_targets() {
        let messages: Vec<_> = (0..40)
            .map(|i| {
                if i % 2 == 0 {
                    user(&format!("u{i}"))
                } else {
                    assistant(&format!("a{i}"))
                }
            })
            .collect();
        let nav = navigable_messages(&messages, |_| false);
        assert_eq!(nav.len(), 40);
        // At top of the loaded window boundary (index 24), prev crosses into unloaded 23.
        assert_eq!(prev_target(&nav, Some(24), true, false), Some(23));
        assert_eq!(next_target(&nav, Some(24), false), Some(25));
        assert_eq!(position_of(&nav, Some(24)), Some((25, 40)));
    }

    #[test]
    fn skipped_messages_are_omitted_from_navigation_and_count() {
        let messages = vec![user("u0"), assistant("asking"), assistant("a2"), user("u3")];
        let nav = navigable_messages(&messages, |msg| msg.id == "asking");
        assert_eq!(nav, vec![0, 2, 3]);
        assert_eq!(prev_target(&nav, Some(2), true, false), Some(0));
        assert_eq!(next_target(&nav, Some(0), false), Some(2));
        assert_eq!(position_of(&nav, Some(0)), Some((1, 3)));
        assert_eq!(position_of(&nav, Some(2)), Some((2, 3)));
        assert_eq!(position_of(&nav, Some(1)), None);
    }
}

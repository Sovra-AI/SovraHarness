//! The Cockpit's page: which band stands where. The title row and the row of
//! seats span it; under them the session in front, its card and its
//! conversation are one column that is read, with the rail beside it where the
//! page is wide enough and under the card where it is not.
//!
//! The frame is the drawing's: every band of that column is capped at
//! `cockpit.column_width` and stands `cockpit.gutter` in from both sides, so
//! the card, the lines, the conversation and the message box share their
//! edges. A hairline closes the band of the session in front; none stands
//! between the conversation and the box. The message box is at the foot of
//! the column, and so is the line that starts a session on the calm screen.

use super::*;

impl CodeView {
    /// The Cockpit page.
    pub(in crate::code_view) fn cockpit_page(
        &mut self,
        snapshot: &Snapshot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let shown = self.cockpit_shown(snapshot, cx);
        let Some(shown) = shown.filter(|shown| !shown.seats.is_empty() || snapshot.here.is_some())
        else {
            // No project yet: the first step is the same as everywhere in Code.
            self.cockpit.seated = false;
            return self.welcome(snapshot, cx);
        };
        self.cockpit.seated = true;
        let t = design::tokens(cx);
        // A save that did not work is said the moment its card shows it.
        let trouble = shown.front.as_ref().and_then(|front| front.trouble.clone());
        if trouble != self.cockpit.troubled {
            if let Some(words) = &trouble {
                self.cockpit.said = Some(words.clone());
            }
            self.cockpit.troubled = trouble;
        }
        let said = self.cockpit.said.clone().unwrap_or_default();
        // What belongs to a session that is no longer in front is put away.
        let front_id = shown.front.as_ref().map(|front| front.id.as_str());
        self.cockpit
            .more
            .take_if(|open| Some(open.as_str()) != front_id);
        self.cockpit
            .save_message
            .take_if(|saving| Some(saving.session_id.as_str()) != front_id);
        // The question before work goes into the project is asked on the card
        // of its session. Left open behind another, it would count as a sheet
        // that keeps every new request off a clear screen, and would stand
        // there already open, one press from going in, on the way back.
        self.confirm_bring
            .take_if(|asked| Some(asked.as_str()) != front_id);
        self.cockpit
            .it_said
            .take_if(|room| Some(room.key.as_str()) != front_id);
        if front_id.is_none() {
            self.cockpit.request = None;
        }
        // Words asked for by a card belong to the request that card showed:
        // once another is shown, the box is for a message again.
        let asked = shown.front.as_ref().and_then(|front| match &front.card {
            Card::Approve { call_id, .. } | Card::Ask { call_id, .. } => Some(call_id.as_str()),
            Card::Interrupted { .. }
            | Card::Stuck { .. }
            | Card::Ready { .. }
            | Card::Working { .. }
            | Card::Idle { .. }
            | Card::Sending { .. }
            | Card::Sent => None,
        });
        let stale = match &self.cockpit.mode {
            BoxMode::Message => false,
            BoxMode::Instead { call_id } | BoxMode::OwnAnswer { call_id } => {
                asked != Some(call_id.as_str())
            }
        };
        if stale {
            self.cockpit.mode = BoxMode::Message;
        }
        // Conversations are kept for the sessions that have a seat.
        self.cockpit
            .talks
            .retain(|id, _| shown.seats.iter().any(|seat| seat.id == *id));
        let docked = self.cockpit_docks();
        // A low room is one scroll, with the box before the conversation.
        let low = self.cockpit_low();
        // Only the letters that work on what is in front are named, and only
        // where the page has a line to spare: in a snug room the line goes to
        // the conversation.
        let hints = (self.cockpit.width >= design::WidthClass::Large && !self.cockpit_snug())
            .then(|| {
                let card = shown.front.as_ref().map(|front| &front.card);
                Self::cockpit_key_hints(card, shown.seats.len(), cx)
            })
            .flatten();
        self.cockpit_reveal_hold(shown.hold.is_some(), window);
        let banners = self.cockpit_banners(&shown, &self.cockpit.hold_place, cx);
        // A narrow page keeps more of its width for what is read.
        let gutter = if self.cockpit.width == design::WidthClass::Compact {
            t.space.medium
        } else {
            t.cockpit.gutter
        };
        // What is read is one column, capped and centred on a wide page: the
        // band, the card, the lines, the conversation and the box share it.
        let column = |blocks: gpui_kit::Div| {
            div()
                .w_full()
                .min_w_0()
                .flex()
                .justify_center()
                .px(gutter)
                .child(
                    blocks
                        .w_full()
                        .min_w_0()
                        .max_w(t.cockpit.column_width)
                        .gap(t.cockpit.gap),
                )
        };
        let mut left = v_flex().flex_1().min_w_0();
        let mut beside = None;
        if let Some(front) = &shown.front {
            let band = self.cockpit_focus_band(front, &shown, cx);
            let card = self.cockpit_card(front, window, cx);
            let rail = self.cockpit_rail(front, docked, cx);
            let talk = self.cockpit_talk(front, &shown, low, window, cx);
            // Who is next leads the one row over the box, as in the drawing:
            // before what waits to be read and the drafts kept elsewhere.
            let next = shown.next.as_ref().map(|next| Self::cockpit_next(next, cx));
            let message = self.cockpit_message(front, &shown.seats, next, window, cx);
            let top = v_flex().child(
                v_flex()
                    .w_full()
                    .min_w_0()
                    .gap(t.cockpit.inset)
                    .child(band)
                    .child(card),
            );
            // The lines about what was just decided stand straight under the
            // card, as in the design. Where the rail has no room beside the
            // card it comes after them: a held answer's Cancel is there for
            // five seconds and must not be pushed down by a list of files.
            let (top, lower) = if docked {
                beside = Some(rail);
                (top, v_flex().children(banners).child(talk))
            } else {
                (top.children(banners).child(rail), v_flex().child(talk))
            };
            let top = column(top)
                .flex_shrink_0()
                .py(t.cockpit.band_pad)
                .border_b_1()
                .border_color(cx.theme().border);
            let lower = column(lower).pt(t.cockpit.gap);
            // In a low room the conversation is as tall as its rows and the
            // page scrolls; elsewhere it takes the room that is left.
            let lower = if low {
                lower.flex_shrink_0()
            } else {
                lower.flex_1()
            };
            // No line between the conversation and the box: only room.
            let message = message.map(|message| {
                column(v_flex().child(message))
                    .flex_shrink_0()
                    .pt(t.space.small)
            });
            left = if low {
                left.child(top)
                    .children(message)
                    .child(lower.pb(t.cockpit.band_pad))
            } else {
                left.child(top)
                    .child(lower)
                    .children(message.map(|message| message.pb(t.cockpit.band_pad)))
            };
        } else if let Some(calm) = &shown.calm {
            let calm = self.cockpit_calm(calm, cx);
            // The list takes the letters; the line that starts a session stands
            // beside it, never inside, so what is typed there stays typed.
            // It shows no edge of its own while it has the keyboard: it is as
            // long as its list and scrolls in the room over the pill, so an
            // edge round it would be a frame cut off at the foot. The rows
            // and the controls in it show the keyboard when it is on them.
            let calm = div()
                .id("code-cockpit-calm-keys")
                .test_support()
                .w_full()
                .min_w_0()
                .child(self.cockpit_keyed(
                    v_flex().w_full().min_w_0().child(calm),
                    true,
                    keys::Edge::None,
                    cx,
                ));
            // The line that starts a session is the same pill as a session's
            // message box and stands where that one does: at the foot of the
            // column. The calm screen takes the room over it and scrolls
            // there, as in the drawing, so the pill stays where it is however
            // many sessions are listed. Only a low room is one scroll, pill
            // last: pinned there, it would leave nothing of the list to read.
            let start = self.cockpit_start_box(&shown.seats, window, cx);
            let calm = column(v_flex().children(banners).child(calm)).pt(t.cockpit.gap);
            left = left
                .child(if low {
                    calm.flex_shrink_0().into_any_element()
                } else {
                    // The list stands in a layer over its room, as the rows
                    // of a conversation do, so however long it is it never
                    // makes the page taller.
                    div()
                        .relative()
                        .w_full()
                        .min_w_0()
                        .flex_1()
                        .min_h(t.cockpit.talk_min_height)
                        .child(
                            div()
                                .id("code-cockpit-calm-room")
                                .test_support()
                                .absolute()
                                .top_0()
                                .left_0()
                                .size_full()
                                .overflow_y_scroll()
                                .child(calm),
                        )
                        .into_any_element()
                })
                .child(
                    column(v_flex().child(start))
                        .flex_shrink_0()
                        .pt(t.space.small)
                        .pb(t.cockpit.band_pad),
                );
        }
        v_flex()
            .id("code-cockpit")
            .test_support()
            .role(Role::Group)
            .aria_label(readout::COCKPIT)
            .key_context("CodeCockpit")
            .relative()
            .flex_1()
            .size_full()
            .min_w_0()
            .min_h_0()
            // A short window at a large text size has less room than the bands
            // take: the page scrolls as one. In an ordinary window it has
            // nothing to scroll: the conversation takes the room that is left
            // (down to `cockpit.talk_floor`) and scrolls by itself.
            .overflow_y_scroll()
            .track_scroll(&self.cockpit.page)
            .child(design::width_probe(cx, |view: &mut Self| {
                &mut view.cockpit.width
            }))
            .child(design::room_points_probe(cx, |view: &mut Self| {
                &mut view.cockpit.room
            }))
            .child(self.cockpit_title(&shown, cx))
            .children(Self::cockpit_outside(shown.outside, cx))
            .child(self.cockpit_presence(&shown.seats, cx))
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .flex_1()
                    .items_stretch()
                    .child(left)
                    .children(beside),
            )
            .children(hints)
            .child(
                // What moved and what was sent, for a screen reader. The lines
                // under the card show the same to the eye, so it takes no room.
                div()
                    .id("code-cockpit-said")
                    .test_support()
                    .role(Role::Status)
                    .aria_label(said)
                    .absolute()
                    .top_0()
                    .left_0()
                    .size(t.space.hair),
            )
            .into_any_element()
    }

    /// Brings the line of a held answer onto the screen when it begins.
    /// **Cancel** is there for five seconds: in a short window, under a tall
    /// card, nobody should have to scroll to find it in that time. After that
    /// the page is the reader's to scroll.
    fn cockpit_reveal_hold(&mut self, held: bool, window: &mut Window) {
        let left = match self.cockpit.hold_reveal {
            Reveal::No => return,
            Reveal::Frames(_) if !held => {
                self.cockpit.hold_reveal = Reveal::No;
                return;
            }
            Reveal::Frames(left) => left,
        };
        // On the first of these frames the line is only drawn: where it stands
        // is known from the frame after. The page under it can still settle
        // (the next session's card replaces the one that was answered), so it
        // is looked at on a few frames, not one.
        if left < REVEAL_FRAMES {
            let (line, room) = (self.cockpit.hold_place.bounds(), self.cockpit.page.bounds());
            let mut offset = self.cockpit.page.offset();
            // A line taller than the page's room (large text in a short
            // window) is shown by its end: that is where Cancel is.
            if line.bottom() > room.bottom() {
                offset.y -= line.bottom() - room.bottom();
            } else if line.top() < room.top() {
                offset.y += room.top() - line.top();
            }
            offset.y = offset
                .y
                .max(-self.cockpit.page.max_offset().y)
                .min(gpui_kit::Pixels::ZERO);
            self.cockpit.page.set_offset(offset);
        }
        self.cockpit.hold_reveal = match left.saturating_sub(1) {
            0 => Reveal::No,
            left => {
                window.request_animation_frame();
                Reveal::Frames(left)
            }
        };
    }
}

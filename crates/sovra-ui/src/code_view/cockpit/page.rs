//! The Cockpit's page: which band stands where. The title row and the row of
//! seats span it; under them the session in front, its card and its
//! conversation are one column that is read, with the rail beside it where the
//! page is wide enough and under the card where it is not.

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
        // Only the letters that work on what is in front are named.
        let hints = (self.cockpit.width >= design::WidthClass::Large && !low)
            .then(|| {
                let card = shown.front.as_ref().map(|front| &front.card);
                Self::cockpit_key_hints(card, cx)
            })
            .flatten();
        self.cockpit_reveal_hold(shown.hold.is_some(), window);
        let banners = Self::cockpit_banners(&shown, &self.cockpit.hold_place, cx);
        // What is read is capped and centred on a wide page.
        let column = |blocks: gpui_kit::Div| {
            div()
                .w_full()
                .min_w_0()
                .flex()
                .justify_center()
                .px(t.space.medium)
                .child(
                    blocks
                        .w_full()
                        .min_w_0()
                        .max_w(t.layout.page_width)
                        .gap(t.space.small),
                )
        };
        let mut left = v_flex().flex_1().min_w_0().pb(t.space.small);
        let mut beside = None;
        if let Some(front) = &shown.front {
            let band = self.cockpit_focus_band(front, &shown, cx);
            let card = self.cockpit_card(front, window, cx);
            let rail = self.cockpit_rail(front, docked, cx);
            let talk = self.cockpit_talk(front, low, window, cx);
            let message = self.cockpit_message(front, &shown.seats, window, cx);
            let top = v_flex().child(band).child(card);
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
                .py(t.space.small)
                .border_b_1()
                .border_color(cx.theme().border);
            let lower = column(lower).pt(t.space.small);
            // In a low room the conversation is as tall as its rows and the
            // page scrolls; elsewhere it takes the room that is left.
            let lower = if low {
                lower.flex_shrink_0()
            } else {
                lower.flex_1()
            };
            let message = message.map(|message| {
                column(v_flex().child(message))
                    .flex_shrink_0()
                    .pt(t.space.small)
            });
            left = if low {
                left.child(top).children(message).child(lower)
            } else {
                left.child(top).child(lower).children(message)
            };
        } else if let Some(calm) = &shown.calm {
            let calm = Self::cockpit_calm(calm, cx);
            // The list takes the letters; the line that starts a session stands
            // beside it, never inside, so what is typed there stays typed.
            let calm = self.cockpit_keyed(v_flex().w_full().min_w_0().child(calm), true, cx);
            let start = self.cockpit_start_box(&shown.seats, window, cx);
            left = left.child(
                column(v_flex().children(banners).child(calm).child(start))
                    .flex_shrink_0()
                    .pt(t.space.small),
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
            // take: the page scrolls as one.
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

//! What the Cockpit draws on one frame, read from the app's state in one go:
//! the seats, what waits, the session in front with everything its header, its
//! card and its rail say, and the lines between them.

use super::*;

/// The session in front, as its header and its card draw it.
pub(super) struct Front {
    pub(super) id: String,
    /// `#1 Claude`, as lines about it name it.
    pub(super) name: String,
    pub(super) seat: Seat,
    pub(super) focus: Focus,
    pub(super) card: Card,
    /// The request the card shows, whole.
    pub(super) ask: Option<AgentAsk>,
    pub(super) row: SessionRow,
    /// Whether its changes are saved, in one line.
    pub(super) changes: String,
    /// The card holds only the start of what it said last.
    pub(super) said_cut: bool,
    /// Whether its changes can be saved now, and why not.
    pub(super) save: rules::Save,
    /// What went wrong with its changes last, with the way on.
    pub(super) trouble: Option<String>,
    /// The message **Save changes** proposes.
    pub(super) save_as: String,
    /// The files it edited, what the request is about first, and how many more
    /// there are than the rail lists.
    pub(super) files: Vec<rules::EditedFile>,
    pub(super) more_files: usize,
    /// Where its work is, when it has a copy of its own.
    pub(super) copy_line: Option<&'static str>,
}

/// Everything the page draws, read from the app's state in one go.
pub(super) struct Shown {
    /// The project's name, or "All projects".
    pub(super) project: String,
    /// The branch of the project's own folder, when a session works there.
    pub(super) branch: Option<String>,
    pub(super) seats: Vec<Seat>,
    pub(super) queue: Vec<Waiting>,
    /// Sessions run outside Sovra that wait for input.
    pub(super) outside: usize,
    /// Sessions of other projects that wait.
    pub(super) elsewhere: usize,
    /// The session in front; `None` for all sessions and while nothing waits.
    pub(super) front: Option<Front>,
    /// What stands in its place then.
    pub(super) calm: Option<calm::CalmShown>,
    /// The answer that is held: "Allow once for #1 Claude · sends in 4 s. …".
    pub(super) hold: Option<String>,
    /// The last thing done, and the words of the way back to its session.
    pub(super) sent: Option<(String, Option<String>)>,
    /// Why something was not sent.
    pub(super) note: Option<String>,
    /// A request that arrived while another session is in front, and why it
    /// waits.
    pub(super) arrival: Option<(String, Option<Need>)>,
    /// Who is next once the session in front is dealt with.
    pub(super) next: Option<rules::NextUp>,
}

impl CodeView {
    /// What the page draws, or `None` while the app's state is gone.
    pub(super) fn cockpit_shown(&self, snapshot: &Snapshot, cx: &App) -> Option<Shown> {
        let shell = self.shell.upgrade()?;
        let shell = shell.read(cx);
        let code = &shell.state.code;
        let models = shell.models_state(cx);
        let cards = here(code);
        let queue = self.cockpit.state.queue(&cards);
        // What a session runs on, only where that is known: another program says
        // so once it has run, Sovra's own helper by what it ran on or will use.
        let model = |card: &AgentCard| {
            if card.engine.is_some() {
                code.engine_options
                    .get(&card.id)
                    .and_then(|options| sovra_core::code::engine_model(options))
                    .map(str::to_owned)
            } else {
                card.runs_on()
                    .and_then(|on| sovra_core::code::ran_on_words(&on, models))
            }
        };
        let seats = rules::seats(&cards, &queue, &model, self.cockpit.state.front.as_ref());
        let front = self.cockpit_front().and_then(|id| {
            let card = cards.iter().find(|card| card.id == id)?;
            let seat = seats.iter().find(|seat| seat.id == id)?.clone();
            let shown = rules::card(
                card,
                code.questions.get(&id),
                self.cockpit.state.hold.as_ref(),
                &self.cockpit.state.dealt_with(&cards),
            );
            let ask = match &shown {
                Card::Approve { call_id, .. } | Card::Ask { call_id, .. } => card
                    .asks
                    .iter()
                    .find(|ask| ask.call_id() == call_id)
                    .cloned(),
                Card::Interrupted { .. }
                | Card::Stuck { .. }
                | Card::Ready { .. }
                | Card::Working { .. }
                | Card::Idle { .. }
                | Card::Sending { .. }
                | Card::Sent => None,
            };
            let focus = rules::focus(
                card,
                code.goals.get(&id),
                code.tails.get(&id),
                model(card).as_deref(),
                &queue,
                crate::notifications_view::now(),
            );
            let git = code.git.get(&id);
            let limit = if self.cockpit_docks() {
                rail::DOCKED_FILES
            } else {
                rail::INLINE_FILES
            };
            // The request the session waits on, whether or not its card shows
            // it now: the file it is about stays marked while an answer is held.
            let (files, more_files) =
                rules::edited(card, ask.as_ref().or(card.asks.first()), limit);
            Some(Front {
                name: rules::name(card),
                seat,
                card: shown,
                ask,
                row: self.session_row(&id, cx)?,
                changes: rules::changes_line(git),
                said_cut: card.said_is_cut(),
                save: rules::save(git),
                trouble: rules::trouble(git),
                save_as: rules::save_message(&focus.goal, card.number),
                files,
                more_files,
                copy_line: rules::copy_line(card),
                focus,
                id,
            })
        });
        let calm = front.is_none().then(|| calm::CalmShown {
            calm: rules::calm(&cards, &queue),
            rows: seats
                .iter()
                .zip(&cards)
                .map(|(seat, card)| {
                    let goal = rules::goal_line(card, code.goals.get(&card.id));
                    (seat.clone(), goal.text().map(str::to_owned))
                })
                .collect(),
        });
        let state = &self.cockpit.state;
        let now = crate::notifications_view::now();
        let arrival = rules::arrival_line(state, &cards).map(|words| {
            let need = state.arrival.as_ref().and_then(|arrival| {
                queue
                    .iter()
                    .find(|waiting| waiting.item == arrival.item)
                    .map(|waiting| waiting.need)
            });
            (words, need)
        });
        let others: Vec<&AgentCard> = code
            .board
            .by_number()
            .into_iter()
            .filter(|card| !code.is_here(&card.id))
            .collect();
        let (project, branch) = match &snapshot.here {
            Some(agents::Here::One(name)) => (
                name.clone(),
                cards
                    .iter()
                    .find(|card| !card.own_copy)
                    .and_then(|card| card.branch.clone()),
            ),
            Some(agents::Here::All) | None => ("All projects".to_owned(), None),
        };
        Some(Shown {
            project,
            branch,
            seats,
            elsewhere: rules::queue(&others, &[]).len(),
            outside: terminal_agents::waiting(&code.board.terminal),
            hold: rules::hold_line(state, &cards, now),
            sent: state
                .sent_words()
                .map(|words| (words, rules::back_label(state, &cards))),
            note: state.note.clone(),
            next: rules::next_up(state, &cards, &model, now),
            arrival,
            queue,
            front,
            calm,
        })
    }
}

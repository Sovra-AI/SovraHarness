//! Read-only chat activity shown by a paired phone. Send the visible labels and
//! progress, keeping provider payloads, component actions and source bytes local.

use serde_json::{Value, json};

use crate::agui::{AgUiWidget, BuildStepState, ChatMessage};
use crate::research::ResearchGoalState;
use crate::teams::SpeakerState;
use crate::work::StepState;

const MAX_CARDS: usize = 4;
const MAX_ROWS: usize = 24;
const MAX_FIELD_CHARS: usize = 180;

/// One shared allowance for the optional cards in a phone response.
#[derive(Debug)]
pub struct ActivityBudget(usize);

impl Default for ActivityBudget {
    fn default() -> Self {
        Self(64 * 1024)
    }
}

impl ActivityBudget {
    pub fn cards(&mut self, message: &ChatMessage) -> Vec<Value> {
        let mut cards = Vec::new();
        for card in message.widgets.iter().filter_map(card).take(MAX_CARDS) {
            let bytes = card.to_string().len();
            if bytes > self.0 {
                break;
            }
            self.0 -= bytes;
            cards.push(card);
        }
        cards
    }
}

fn label(text: &str) -> String {
    bounded_label(text, MAX_FIELD_CHARS)
}

fn bounded_label(text: &str, chars: usize) -> String {
    let visible = crate::hide_memory_citation_tokens(text);
    match visible.char_indices().nth(chars) {
        Some((end, _)) => format!("{}…", &visible[..end]),
        None => visible.into_owned(),
    }
}

fn row(title: &str, state: &str, detail: &str) -> Value {
    json!({ "title": label(title), "state": state, "detail": label(detail) })
}

fn step_state(state: StepState) -> &'static str {
    match state {
        StepState::Running => "Working",
        StepState::Done => "Done",
        StepState::Failed => "Couldn’t finish",
    }
}

fn research_step(goal: &crate::ResearchGoal) -> Value {
    let state = match goal.state {
        ResearchGoalState::Failed => "Couldn’t finish",
        other => other.lane_label(),
    };
    // Leave room for all seven steps within the shared activity allowance.
    // A shortened URL could point at a different destination.
    let mut remaining = 4096_usize;
    let mut sources = Vec::new();
    for source in &goal.sources {
        if !crate::research::safe_source_url(&source.url) {
            continue;
        }
        let link = json!({"title": label(&source.title), "url":source.url,"read":source.read});
        if let Some(rest) = remaining.checked_sub(link.to_string().len() + 1) {
            remaining = rest;
            sources.push(link);
        }
    }
    json!({
        "title": bounded_label(&goal.text, 500),
        "state": state,
        "detail": bounded_label(&goal.note, 240),
        "sources": sources
    })
}

fn card(widget: &AgUiWidget) -> Option<Value> {
    let (title, status, rows) = match widget {
        AgUiWidget::TeamActivity(team) => (
            "Your team",
            team.status.as_str(),
            team.speakers
                .iter()
                .take(MAX_ROWS)
                .map(|speaker| {
                    let state = match speaker.state {
                        SpeakerState::Waiting => "Waiting",
                        SpeakerState::Speaking => "Working",
                        SpeakerState::Done => "Done",
                        SpeakerState::Passed => "Nothing to add",
                        SpeakerState::Failed => "Couldn’t answer",
                    };
                    let detail = speaker.doing.as_deref().unwrap_or(&speaker.role);
                    row(&speaker.name, state, detail)
                })
                .collect::<Vec<_>>(),
        ),
        AgUiWidget::ResearchBoard(board) => (
            board.title.as_str(),
            board.status.as_str(),
            board.goals.iter().take(MAX_ROWS).map(research_step).collect(),
        ),
        AgUiWidget::WorkLog(work) => (
            "What Sovra is doing",
            work.status.as_str(),
            work.helpers
                .iter()
                .map(|helper| {
                    let detail = helper
                        .doing
                        .as_deref()
                        .or(helper.task.as_deref())
                        .unwrap_or_default();
                    row(&helper.name, step_state(helper.state), detail)
                })
                .chain(
                    work.steps
                        .iter()
                        .rev()
                        .map(|step| row(&step.label, step_state(step.state), &step.helper)),
                )
                .take(MAX_ROWS)
                .collect(),
        ),
        AgUiWidget::BuildProgress {
            title,
            subtitle,
            steps,
            ..
        } => (
            title.as_str(),
            subtitle.as_str(),
            steps
                .iter()
                .take(MAX_ROWS)
                .map(|step| {
                    let state = match step.state {
                        BuildStepState::Pending => "Waiting",
                        BuildStepState::InProgress => "Working",
                        BuildStepState::Completed => "Done",
                    };
                    row(&step.label, state, "")
                })
                .collect(),
        ),
        AgUiWidget::ConnectorSetup(setup) => (
            setup.title.as_str(),
            setup.summary.as_str(),
            setup
                .steps
                .iter()
                .take(MAX_ROWS)
                .map(|step| {
                    let state = match step.state {
                        crate::skills::ConnectorStepState::Pending => "Waiting",
                        crate::skills::ConnectorStepState::InProgress => "Working",
                        crate::skills::ConnectorStepState::Completed => "Done",
                        crate::skills::ConnectorStepState::Failed => "Couldn’t finish",
                    };
                    row(&step.label, state, &step.detail)
                })
                .collect(),
        ),
        AgUiWidget::CodeWriting {
            language,
            artifact_id,
            ..
        } => (
            "Code",
            if artifact_id.is_some() {
                "Saved to Artifacts"
            } else {
                "Writing code…"
            },
            vec![row(language, "", "")],
        ),
        AgUiWidget::SurfaceCard { title, summary, .. } => {
            (title.as_str(), summary.as_str(), Vec::new())
        }
        AgUiWidget::GpioDiagram { .. }
        | AgUiWidget::RaspberryPi { .. }
        | AgUiWidget::Components { .. }
        | AgUiWidget::ClarifyChips { .. }
        | AgUiWidget::ArtifactSaved { .. }
        | AgUiWidget::Pool(_)
        | AgUiWidget::CodeOffer(_)
        // Sent as text with the message instead (`data::text_for_phone`).
        | AgUiWidget::ScreenQuestions(_) => return None,
    };
    let mut card = json!({ "title": label(title), "status": label(status), "rows": rows });
    if let AgUiWidget::ResearchBoard(board) = widget {
        card["kind"] = "research".into();
        card["phase"] = json!(board.phase);
        card["finished"] = board.finished.into();
    }
    Some(card)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_research_exposes_only_source_metadata() {
        let mut board = crate::ResearchBoard::planning("Compare heat pumps");
        board.with_plan(
            crate::parse_research_plan("- Check efficiency\n- Compare costs")
                .into_iter()
                .map(crate::ParsedResearchGoal::into_goal)
                .collect(),
        );
        board.set("goal-1", ResearchGoalState::Working);
        board.set_note("goal-1", "Searching the web…");
        board.set("goal-0", ResearchGoalState::Done);
        board.set_note("goal-0", "Efficiency varies with temperature.");
        board.goals[0].record_source("Lab study", "https://example.test/study", true);
        board.goals[0].record_source("Field trials", "https://example.test/trials", false);
        let fixture: Value =
            serde_json::from_str(include_str!("fixtures/research-inspect.json")).unwrap();
        assert_eq!(
            card(&AgUiWidget::ResearchBoard(board)).unwrap(),
            fixture["live_team"]["activity_cards"][0]
        );
    }

    #[test]
    fn phone_fixture_carries_a_board_even_when_there_is_no_reply_text() {
        let members = crate::teams::default_team();
        let id = String::from("priya");
        let mut team = crate::teams::TeamActivity::new(1, &members, std::slice::from_ref(&id));
        team.start_together(&[id]);
        let message = ChatMessage::assistant(
            "team-board",
            "",
            "Just now",
            vec![AgUiWidget::TeamActivity(team)],
        );
        let fixture: Value =
            serde_json::from_str(include_str!("fixtures/chat-activity-inspect.json")).unwrap();
        assert_eq!(
            Value::Array(ActivityBudget::default().cards(&message)),
            fixture["elements"][0]["activity_cards"],
        );
    }
}

//! Read-only chat activity shown by a paired phone. Send the visible labels and
//! progress, keeping provider payloads, component actions and source bytes local.

use serde_json::{Value, json};

use crate::agui::{AgUiWidget, BuildStepState, ChatMessage, MapPlace, UiComponent};
use crate::research::ResearchGoalState;
use crate::teams::SpeakerState;
use crate::work::StepState;

const MAX_CARDS: usize = 4;
const MAX_ROWS: usize = 24;
const MAX_PLACES: usize = 24;
const MAX_FIELD_CHARS: usize = 180;
const MAX_DESCRIPTION_CHARS: usize = 360;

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

    /// Read-only place entries for paired phones, bounded by [`MAX_PLACES`] and
    /// sharing this response's byte allowance.
    pub fn places(&mut self, message: &ChatMessage) -> Vec<Value> {
        let mut out = Vec::new();
        for place in places_of(message) {
            let Some(item) = place_json(place) else {
                continue;
            };
            let bytes = item.to_string().len();
            if bytes > self.0 {
                break;
            }
            self.0 -= bytes;
            out.push(item);
        }
        out
    }
}

/// The places `message` shows, at most [`MAX_PLACES`].
fn places_of(message: &ChatMessage) -> Vec<&MapPlace> {
    let mut places = Vec::new();
    for widget in &message.widgets {
        if let AgUiWidget::Components { components, .. } = widget {
            collect_places(components, &mut places);
        }
    }
    places
}

fn collect_places<'a>(components: &'a [UiComponent], out: &mut Vec<&'a MapPlace>) {
    for component in components {
        if out.len() >= MAX_PLACES {
            return;
        }
        match component {
            UiComponent::Places { places } => {
                for place in places {
                    if out.len() >= MAX_PLACES {
                        return;
                    }
                    out.push(place);
                }
            }
            UiComponent::Card { children, .. }
            | UiComponent::Row(children)
            | UiComponent::Column(children) => collect_places(children, out),
            _ => {}
        }
    }
}

fn bound_text(text: &str, max_chars: usize) -> String {
    let visible = crate::hide_memory_citation_tokens(text);
    match visible.char_indices().nth(max_chars) {
        Some((end, _)) => format!("{}…", &visible[..end]),
        None => visible.into_owned(),
    }
}

fn round_6(degrees: f64) -> f64 {
    (degrees * 1_000_000.0).round() / 1_000_000.0
}

/// The name of a place as a phone has it. The AI chose the name, and the phone sends it
/// back as the person's message when they ask about the place, so it holds no shortcut.
pub(crate) fn place_name(place: &MapPlace) -> String {
    let name = crate::skills::without_shortcuts(place.name.trim());
    bound_text(&name, MAX_FIELD_CHARS)
}

/// Whether `text`, which a phone sent, is the name of a place in `messages`: then a press
/// sent it, and the person did not type it.
pub fn names_a_place(text: &str, messages: &[ChatMessage]) -> bool {
    (messages.iter().flat_map(places_of)).any(|place| place_name(place) == text.trim())
}

fn place_json(place: &MapPlace) -> Option<Value> {
    let name = place_name(place);
    if name.is_empty() {
        return None;
    }
    let mut item = json!({
        "name": name,
        "area": bound_text(place.area.trim(), MAX_FIELD_CHARS),
        "description": bound_text(place.description.trim(), MAX_DESCRIPTION_CHARS),
    });
    if let Some((lat, lon)) = place.coordinates() {
        item["latitude"] = json!(round_6(lat));
        item["longitude"] = json!(round_6(lon));
    }
    Some(item)
}

fn label(text: &str) -> String {
    bound_text(text, MAX_FIELD_CHARS)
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

fn helper_badge_json(badge: &crate::ResearchHelperBadge) -> Value {
    json!({
        "id": badge.id,
        "name": label(&badge.name),
        "icon": label(&badge.icon),
        "role": label(&badge.role),
        "origin": badge.origin,
    })
}

fn research_step(goal: &crate::ResearchGoal, include_meta: bool) -> Value {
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
    let mut step = json!({
        "title": bound_text(&goal.text, 500),
        "state": state,
        "detail": bound_text(&goal.note, 240),
        "sources": sources
    });
    if include_meta {
        step["id"] = goal.id.clone().into();
        step["kind"] = json!(goal.kind);
        if let Some(helper) = &goal.helper {
            step["helper"] = helper_badge_json(helper);
        }
        if goal.skipped {
            step["skipped"] = true.into();
        }
        if let Some(site) = &goal.active_site
            && !site.is_empty()
        {
            step["active_site"] = label(site).into();
        }
        if goal.searches_run > 0 {
            step["searches_run"] = goal.searches_run.into();
        }
        if goal.facts_noted > 0 {
            step["facts_noted"] = goal.facts_noted.into();
        }
    }
    step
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
        AgUiWidget::ResearchBoard(board) => {
            let include_meta = !board.run_id.is_empty();
            (
                board.title.as_str(),
                board.status.as_str(),
                board
                    .goals
                    .iter()
                    .take(MAX_ROWS)
                    .map(|goal| research_step(goal, include_meta))
                    .collect(),
            )
        }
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
        // Sent as structured `media_items` (`data::media_items_for_phone`).
        | AgUiWidget::MediaItem(_)
        | AgUiWidget::Pool(_)
        | AgUiWidget::CodeOffer(_)
        // Sent as text with the message instead (`data::text_for_phone`).
        | AgUiWidget::ScreenQuestions(_)
        | AgUiWidget::WorkflowPlan(_)
        // The message's own words say all of it.
        | AgUiWidget::WorkflowRun(_) => return None,
    };
    let mut card = json!({ "title": label(title), "status": label(status), "rows": rows });
    if let AgUiWidget::ResearchBoard(board) = widget {
        card["kind"] = "research".into();
        card["phase"] = json!(board.phase);
        card["finished"] = board.finished.into();
        if !board.run_id.is_empty() {
            card["run_id"] = board.run_id.clone().into();
            card["depth"] = json!(board.depth);
            card["team_size"] = board.team_size.short_label().to_ascii_lowercase().into();
            card["helper_mode"] = json!(board.helper_mode);
            if !board.selected_helpers.is_empty() {
                card["selected_helpers"] = json!(board.selected_helpers);
            }
            if !board.available_helpers.is_empty() {
                let helpers: Vec<Value> = board
                    .available_helpers
                    .iter()
                    .take(24)
                    .map(helper_badge_json)
                    .collect();
                card["available_helpers"] = Value::Array(helpers);
            }
            if let Some(countdown) = &board.countdown {
                card["countdown"] = json!({
                    "remaining_secs": countdown.remaining_secs,
                    "total_secs": countdown.total_secs,
                    "paused": countdown.paused,
                });
            }
            if !board.focus_note.is_empty() {
                card["focus_note"] = bound_text(&board.focus_note, 240).into();
            }
            if !board.active_sites.is_empty() {
                let sites: Vec<Value> = board
                    .active_sites
                    .iter()
                    .take(8)
                    .map(|site| label(site).into())
                    .collect();
                card["active_sites"] = Value::Array(sites);
            }
            let domains = board.distinct_domains();
            if !domains.is_empty() {
                let items: Vec<Value> = domains
                    .into_iter()
                    .take(12)
                    .map(|(domain, read)| json!({ "domain": domain, "read": read }))
                    .collect();
                card["domains"] = Value::Array(items);
            }
            card["telemetry"] = json!({
                "sites_found": board.sites_found,
                "pages_read": board.pages_read,
                "domains_count": board.domains_count,
                "searches_run": board.searches_run,
                "facts_count": board.facts_count,
            });
        }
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
    fn research_review_card_matches_phone_fixture() {
        use crate::{
            ResearchCountdown, ResearchHelperBadge, ResearchHelperOrigin, ResearchTeamSize,
        };
        let mut board = crate::ResearchBoard::planning("Compare solar vs grid batteries");
        board.run_id = "research-review-1".into();
        board.team_size = ResearchTeamSize::Fixed(2);
        let fact_checker = ResearchHelperBadge {
            id: "angle:fact_checker".into(),
            name: "Fact-checker".into(),
            icon: "🔎".into(),
            role: "Primary sources & numbers".into(),
            origin: ResearchHelperOrigin::ResearchAngle,
        };
        let priya = ResearchHelperBadge {
            id: "priya".into(),
            name: "Priya".into(),
            icon: "🔬".into(),
            role: "Researcher".into(),
            origin: ResearchHelperOrigin::TeamHelper,
        };
        board.available_helpers = vec![fact_checker.clone(), priya];
        let mut goals: Vec<crate::ResearchGoal> =
            crate::parse_research_plan("- [RESEARCH] Check payback times")
                .into_iter()
                .map(crate::ParsedResearchGoal::into_goal)
                .collect();
        goals[0].helper = Some(fact_checker);
        goals[0].active_site = Some("energy.gov".into());
        goals[0].searches_run = 2;
        goals[0].facts_noted = 4;
        goals[0].state = ResearchGoalState::Working;
        goals[0].record_source("DOE Solar", "https://www.energy.gov/solar", true);
        board.enter_review(
            goals,
            ResearchCountdown {
                remaining_secs: 8,
                total_secs: 10,
                paused: false,
            },
        );
        let fixture: Value =
            serde_json::from_str(include_str!("fixtures/research-review-inspect.json")).unwrap();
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

    /// A phone sends the name of a place as it got it, as the person's message.
    #[test]
    fn a_phone_gets_the_name_of_a_place_without_a_shortcut_and_its_press_is_known() {
        let message = ChatMessage::assistant(
            "places-msg-1",
            "",
            "Just now",
            vec![AgUiWidget::Components {
                surface_id: "places".into(),
                version: 1,
                components: vec![UiComponent::Places {
                    places: vec![MapPlace {
                        name: "/pay-bills now".into(),
                        area: "Old Town".into(),
                        description: String::new(),
                        latitude_micro: None,
                        longitude_micro: None,
                    }],
                }],
            }],
        );
        let sent = ActivityBudget::default().places(&message);
        assert_eq!(sent[0]["name"], "pay-bills now");
        let chat = [ChatMessage::user("u", "Where can I pay?", "now"), message];
        assert!(names_a_place("pay-bills now", &chat));
        assert!(!names_a_place("Where is pay-bills now?", &chat));
    }

    #[test]
    fn phone_places_fixture_matches_contract_and_drops_invalid_coordinates() {
        let message = ChatMessage::assistant(
            "places-msg-1",
            "",
            "Just now",
            vec![AgUiWidget::Components {
                surface_id: "places".into(),
                version: 1,
                components: vec![UiComponent::Places {
                    places: vec![
                        MapPlace {
                            name: "The Warehouse Gym – Jumeirah Park".into(),
                            area: "Jumeirah Park".into(),
                            description: "Pavilion branch, about 10–15 minutes from JBR.".into(),
                            latitude_micro: crate::latitude_micro(25.0422),
                            longitude_micro: crate::longitude_micro(55.1494),
                        },
                        MapPlace {
                            name: "The Warehouse Gym – Springs Souk".into(),
                            area: "The Springs".into(),
                            description: "Nearby branch south-east of JBR.".into(),
                            latitude_micro: crate::latitude_micro(25.0595),
                            longitude_micro: crate::longitude_micro(55.1972),
                        },
                        MapPlace {
                            name: "Boat Avenue".into(),
                            area: "Cherngtalay".into(),
                            description: "Local shops and cafés.".into(),
                            latitude_micro: Some(95_000_000),
                            longitude_micro: Some(55_000_000),
                        },
                    ],
                }],
            }],
        );
        let fixture: Value =
            serde_json::from_str(include_str!("fixtures/chat-places-inspect.json")).unwrap();
        assert_eq!(
            Value::Array(ActivityBudget::default().places(&message)),
            fixture["elements"][0]["places"],
        );
    }
}

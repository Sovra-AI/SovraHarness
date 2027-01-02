//! Interpret the planner's revised list against the steps the reader reviewed.

use std::collections::HashSet;

use sovra_core::{ParsedResearchGoal, ResearchBoard, ResearchGoalKind, parse_research_plan};

use super::MAX_RESEARCH_GOALS;

pub(super) const INSTRUCTION: &str = "\
You are a research planner editing an existing numbered plan. Return only the changes as bullets. The app keeps all other included questions and the write-up automatically. Never repeat them. Ignore skipped topics.
Follow the latest request. Keep the reader's language, named subjects, places, dates and constraints. Match full helper IDs to topics. Each question should be searchable on its own.
Use these exact formats, replacing the placeholders. Use the actual step numbers from the current plan.
Add a new topic:
- [RESEARCH | helper=<id>] <new question>
Change an existing question:
- [RESEARCH | helper=<id>] [revises 2] <replacement question>
Combine steps:
- [RESEARCH | helper=<id>] [revises 1,3] <one question covering both steps>
Change the final write-up:
- [DELIVERABLE] <new writing task>
For every edit or merge the [revises ...] marker is required. Only add topics missing from the plan. Do not answer or explain.";
/// Planners sometimes insert a qualifier when copying a long question back.
/// Require every original word in order so changing a date, city or product
/// still produces a separate question.
pub(super) fn covers(previous: &str, proposed: &str) -> bool {
    let previous = previous.trim_end_matches(['.', '?']).to_lowercase();
    let proposed = proposed.trim_end_matches(['.', '?']).to_lowercase();
    if previous == proposed {
        return true;
    }
    let count = previous.split_whitespace().count();
    let extra = proposed.split_whitespace().count().saturating_sub(count);
    if extra == 0 || extra > 2 || extra * 10 > count {
        return false;
    }
    let mut words = proposed.split_whitespace();
    previous
        .split_whitespace()
        .all(|word| words.any(|w| w == word))
}

/// Keep checked questions even when a model returns only the new bullets.
/// A replacement must name the old step, since order can change on every edit.
pub(super) fn reconcile(
    board: &ResearchBoard,
    text: &str,
    previous_note: &str,
) -> Result<Vec<ParsedResearchGoal>, String> {
    const INVALID: &str = "The reply had no usable research steps. Try describing what to add.";
    const UNKNOWN: &str = "The reply referred to a missing or skipped step. Please try again.";
    // The normal parser also accepts unstructured prose. A refusal or a
    // preamble must never become a new question in an existing plan.
    let bullets = text
        .lines()
        .map(str::trim)
        .filter(|line| {
            let upper = line.to_ascii_uppercase();
            line.starts_with(['-', '*', '•'])
                || line.starts_with(char::is_numeric)
                || ["[RESEARCH", "[DELIVERABLE", "RESEARCH:", "DELIVERABLE:"]
                    .iter()
                    .any(|tag| upper.starts_with(tag))
        })
        .collect::<Vec<_>>()
        .join("\n");
    let mut plan = parse_research_plan(&bullets);
    let mut replaced = HashSet::new();
    for goal in &mut plan {
        if let Some(marked) = goal.text.strip_prefix("[revises ") {
            let (steps, topic) = marked.split_once(']').ok_or(UNKNOWN)?;
            if topic.trim().is_empty() {
                return Err(INVALID.into());
            }
            for step in steps.split(',') {
                let index = step
                    .trim()
                    .parse::<usize>()
                    .ok()
                    .and_then(|i| i.checked_sub(1))
                    .ok_or(UNKNOWN)?;
                if !board
                    .goals
                    .get(index)
                    .is_some_and(|old| !old.skipped && old.kind == goal.kind)
                {
                    return Err(UNKNOWN.into());
                }
                replaced.insert(index);
            }
            goal.text = topic.trim().to_owned();
        }
    }
    let mut topics = HashSet::new();
    plan.retain(|g| {
        g.kind == ResearchGoalKind::Deliverable || topics.insert(g.text.to_lowercase())
    });
    if plan.is_empty() {
        return Err(INVALID.into());
    }
    let mut kept = Vec::new();
    let mut summary = None;
    for (index, old) in board.goals.iter().enumerate() {
        if old.skipped
            || replaced.contains(&index)
            || plan
                .iter()
                .any(|new| old.kind == new.kind && covers(&old.text, &new.text))
        {
            continue;
        }
        let item = ParsedResearchGoal {
            index,
            kind: old.kind,
            text: old.text.clone(),
            helper_hint: old.helper.as_ref().map(|h| h.id.clone()),
        };
        match old.kind {
            ResearchGoalKind::Research => kept.push(item),
            ResearchGoalKind::Deliverable => summary = Some(item),
        }
    }
    if kept.len() + topics.len() > MAX_RESEARCH_GOALS {
        return Err(format!(
            "A plan can have up to {MAX_RESEARCH_GOALS} questions. Skip a step or ask to combine related questions."
        ));
    }
    if !board.focus_note.is_empty()
        && board.focus_note != previous_note
        && plan.iter().all(|new| {
            board
                .goals
                .iter()
                .any(|old| old.kind == new.kind && old.text.eq_ignore_ascii_case(&new.text))
        })
    {
        return Err("The questions are unchanged. Try rewording your note or start with these questions and your note.".into());
    }
    if !plan.iter().any(|g| g.kind == ResearchGoalKind::Deliverable) {
        plan.extend(summary);
    }
    kept.extend(plan);
    Ok(kept)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reconcile(board: &ResearchBoard, text: &str) -> Result<Vec<ParsedResearchGoal>, String> {
        super::reconcile(board, text, "")
    }

    fn plan() -> ResearchBoard {
        let mut board = ResearchBoard::planning("Home heating");
        board.goals = parse_research_plan("- [RESEARCH] Check efficiency\n- [RESEARCH] Compare costs\n- [DELIVERABLE] Write summary")
            .into_iter().map(ParsedResearchGoal::into_goal).collect();
        board.focus_note = "Include grants".into();
        board
    }

    #[test]
    fn a_reply_with_only_an_addition_keeps_the_reviewed_questions_and_summary() {
        let updated = reconcile(
            &plan(),
            "- [RESEARCH] Include grants\n- [RESEARCH] Include grants",
        )
        .unwrap();
        let topics: Vec<_> = updated.iter().map(|g| g.text.as_str()).collect();
        assert_eq!(
            topics,
            [
                "Check efficiency",
                "Compare costs",
                "Include grants",
                "Write summary"
            ]
        );
    }

    #[test]
    fn adding_a_qualifier_to_a_long_question_does_not_duplicate_it_on_the_next_edit() {
        let mut board = plan();
        board.goals[0].text =
            "Compare theft and insurance costs for folding and regular bicycles in London.".into();
        let updated = reconcile(
            &board,
            "- [RESEARCH] Compare theft and bicycle insurance costs for folding and regular bicycles in London.\n- [RESEARCH] Compare theft and insurance costs for folding and regular bicycles in Paris.\n- [RESEARCH] Compare carbon footprints",
        )
        .unwrap();
        assert_eq!(updated.len(), 5);
        assert_eq!(
            updated.iter().filter(|g| g.text.contains("London")).count(),
            1
        );
        assert!(updated.iter().any(|g| g.text.contains("Paris")));
    }

    #[test]
    fn changing_just_the_write_up_keeps_all_research_questions() {
        let updated = reconcile(&plan(), "- [DELIVERABLE] Write a comparison table").unwrap();
        assert_eq!(updated.len(), 3);
        assert_eq!(updated[2].text, "Write a comparison table");
    }

    #[test]
    fn a_merge_can_cover_multiple_questions_but_cannot_reference_a_skipped_question() {
        let mut board = plan();
        let text = "- [RESEARCH] [revises 1,2] Compare costs and efficiency including grants";
        let merged = reconcile(&board, text).unwrap();
        assert_eq!(merged.len(), 2);
        assert_eq!(
            merged[0].text,
            "Compare costs and efficiency including grants"
        );
        board.goals[0].skipped = true;
        assert!(reconcile(&board, text).is_err());
    }

    #[test]
    fn a_no_op_or_an_overfull_plan_can_be_retried_without_losing_a_question() {
        assert!(
            reconcile(
                &plan(),
                "- [RESEARCH] Check efficiency\n- [RESEARCH] Compare costs"
            )
            .is_err()
        );
        let extra = (0..5)
            .map(|i| format!("- [RESEARCH] Local grant {i}"))
            .collect::<Vec<_>>()
            .join("\n");
        assert!(reconcile(&plan(), &extra).is_err());
    }
}

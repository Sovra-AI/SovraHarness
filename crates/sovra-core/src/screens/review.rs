//! A first look at a new screen through a designer's eyes. Small models settle for one
//! plain list however good their instructions are, so a bland first draft goes back once
//! with what to improve. The person never sees it, and the second draft always passes:
//! a simple form may be right as it is.

use super::ScreenSpec;

/// What would make this look designed, in words for the model that wrote it. Empty
/// means it is good enough to show.
pub fn design_notes(spec: &ScreenSpec) -> Vec<String> {
    let (script, all) = (&spec.script, format!("{}\n{}", spec.html, spec.script));
    let uses = |words: &[&str]| words.iter().any(|word| all.contains(word));
    let mut notes = Vec::new();
    if spec.sources.is_empty() && !uses(&["ui.rows(", "ui.stat("]) {
        // A tool the person types into, not a view of records: only its polish counts.
        if spec.css.trim().is_empty() && !uses(&["ui.header(", "class=", "class:"]) {
            notes.push("It has no design yet. Give it a `ui.header`, group related fields, and show the result large with `ui.hero`.".to_owned());
        }
        return notes;
    }
    if !uses(&["ui.hero("]) && !spec.css.contains("font-size") {
        notes.push("Nothing stands out. Open with `ui.hero`: the one thing this person must know now, said in words, such as \"2 cases need you this week\", with a note naming the most urgent record.".to_owned());
    }
    let shapes = [
        &["ui.chart(", "new Chart(", "echarts.", "<svg", "d3."][..],
        &["ui.timeline(", "FullCalendar."],
        &["ui.board("],
        &["ui.table(", "new Tabulator("],
        &["ui.list("],
        &["ui.stat(", "ui.progress("],
    ]
    .iter()
    .filter(|names| uses(names))
    .count();
    if shapes < 2 {
        notes.push("It shows the records in only one way. Add a second view that answers another question: `ui.chart` for how they divide up or change, `ui.timeline` for what is coming, or `ui.board` for stages.".to_owned());
    }
    if !uses(&[
        "tone:",
        "\"bad\"",
        "\"warn\"",
        "'bad'",
        "'warn'",
        "class: \"bad",
    ]) {
        notes.push("Nothing shows what is urgent. Set `tone` to \"bad\" for late, \"warn\" for soon and \"good\" for fine.".to_owned());
    }
    if !uses(&["ui.icon(", "icon:", "icon :"]) {
        notes.push("Add an `icon` to the hero and to each kind of record.".to_owned());
    }
    let lower = all.to_lowercase();
    if ["dashboard</h1>", "dashboard\"", "dashboard'"]
        .iter()
        .any(|name| lower.contains(name))
    {
        notes.push("\"Dashboard\" says nothing. Use a heading in the person's own terms, such as \"Your caseload\".".to_owned());
    }
    if script.contains("ui.hero(") && script.matches("ui.hero(").count() > 1 {
        notes.push("Use `ui.hero` once. Make the other figures `ui.stat`.".to_owned());
    }
    notes
}

#[cfg(test)]
mod tests {
    use super::*;

    fn notes(script: &str) -> Vec<String> {
        let source = |name: &str| super::super::ScreenSource {
            name: name.into(),
            label: "Cases".into(),
            service_id: "court".into(),
            service_name: "Court".into(),
            tool: "list".into(),
            arguments: serde_json::json!({}),
        };
        let sources = vec![source("cases"), source("close")];
        let spec =
            ScreenSpec::new("", "<div id='a'></div>", "", script, sources).expect("a screen");
        design_notes(&spec)
    }

    #[test]
    fn one_plain_list_is_sent_back_and_the_guides_own_example_is_not() {
        let bland = notes("ui.header('Case Dashboard'); ui.list(rows, r => ({title: r.title}))");
        assert_eq!(bland.len(), 5, "{bland:?}");
        let example = super::super::SCREEN_GUIDE
            .split("```js")
            .nth(1)
            .and_then(|rest| rest.split("```").next())
            .expect("the example");
        assert_eq!(notes(example), Vec::<String>::new());
    }

    #[test]
    fn a_small_tool_is_not_asked_for_charts() {
        let tool = ScreenSpec::new(
            "",
            "<div class='stack'><input></div>",
            "",
            "go()",
            Vec::new(),
        );
        assert!(design_notes(&tool.expect("a tool")).is_empty());
    }
}

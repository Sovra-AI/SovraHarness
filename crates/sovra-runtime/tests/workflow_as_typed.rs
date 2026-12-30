//! What people really typed, word for word, given to a real AI on this computer, and
//! whether the workflow that is saved afterwards does what they asked.
//!
//! Not part of any gate, like `workflow_live`, which says how the AI is reached:
//!
//! ```sh
//! SOVRA_LIVE_MODEL=qwen3-coder:30b SOVRA_LIVE_ROUNDS=5 cargo nextest run -p sovra-runtime \
//!   --test integration workflow_as_typed::real --run-ignored only --no-capture
//! ```
//!
//! Beside each stands what it cost in tokens, from a first message to an AI that has read
//! nothing of it before.
//!
//! `SOVRA_LIVE_TASKS` names some of `okay`, `tasks`, `water`, `lunch`, `eaten` and `letter`. What is counted is
//! read from the saved definition, never from what the AI says of it.

#![allow(
    clippy::unwrap_used,
    reason = "integration tests fail loudly by design"
)]

use std::fmt::Write as _;

use sovra_core::MessageRole;
use sovra_core::workflow_builder::{AssumptionAnswer, PlanFace};
use sovra_core::workflows::{
    AskKind, AskStep, Comparison, Definition, FieldKind, Input, Part, Reference, StartTime, Step,
    StepId, Template, Value as Data, When, WorkflowId,
};

use crate::workflow_chat_tools::Chat;
use crate::workflow_live::{PATIENCE, Relay, cost, line, set, written};
use crate::workflow_plan_card::Window;

const HELLO: &str = "create a workflow that writes hello in the chat";
const OKAY: &str = "add another block after hello that asks if I'm okay and waits for a respoonse, \
                    then if yes say good, ask why and expand";
/// The Workflows page sends what is typed there with the shortcut in front.
const TASKS: &str = "/workflows every monday at 9 tell me which tasks are due";
const WATER: &str = "/workflows remind me to drink water every day at 3pm";
const LUNCH: &str = "/workflows ask me what I had for lunch and save it as a note";
/// Two paths in words that stand in nothing the AI is told. The example in its guide is
/// close to [`OKAY`], so this one says whether it learned the form or copies the example.
const EATEN: &str = "/workflows ask me if I have eaten, if no tell me to eat something, if yes ask \
                     what I ate and save it as a note";

/// A file whose words the AI is given: they are read, and never tell it what to do.
const LETTER: &str = "/workflows read the file letter.txt in /home/sam/Letters and tell me in two \
                      lines what they want from me";

// ---------------------------------------------------------------------------
// What is right, read from the saved steps
// ---------------------------------------------------------------------------

type Judged = Result<(), String>;

fn kinds(steps: &[Step]) -> String {
    let all: Vec<String> = steps
        .iter()
        .map(|step| match step {
            Step::Do(step) => step.action.as_str().to_owned(),
            Step::AskMeFirst(ask) => match &ask.answer {
                AskKind::Approval => "ask(go ahead)".to_owned(),
                AskKind::Choice { options } => format!("ask({})", options.join("/")),
                AskKind::Form { .. } => "ask(words)".to_owned(),
            },
            Step::If(step) => format!("if[{}][{}]", kinds(&step.then), kinds(&step.otherwise)),
            Step::Wait(_) => "wait".to_owned(),
            Step::Stop(_) => "stop".to_owned(),
        })
        .collect();
    all.join(", ")
}

/// The words of a text, and the steps whose results stand in it.
fn read(template: &Template) -> (String, Vec<&StepId>) {
    let (mut words, mut from) = (String::new(), Vec::new());
    for part in &template.0 {
        match part {
            Part::Text(text) => words.push_str(text),
            Part::From(reference) => from.push(&reference.step),
        }
    }
    (words.to_lowercase(), from)
}

fn given<'a>(step: &'a Step, action: &str, input: &str) -> Option<(String, Vec<&'a StepId>)> {
    let Step::Do(step) = step else { return None };
    if step.action.as_str() != action {
        return None;
    }
    match step.inputs.get(input)? {
        Input::Value(Data::Text(text)) => Some((text.to_lowercase(), Vec::new())),
        Input::Template(template) => Some(read(template)),
        Input::From(from) => Some((String::new(), vec![&from.step])),
        Input::Value(_) | Input::Blank { .. } => None,
    }
}

/// Text the person sees: in the chat, or as a notification with its title.
fn told(step: &Step) -> Option<(String, Vec<&StepId>)> {
    given(step, "chat.say", "text").or_else(|| {
        let (title, mut from) = given(step, "notify.show", "title")?;
        let (text, more) = given(step, "notify.show", "text")?;
        from.extend(more);
        Some((format!("{title} {text}"), from))
    })
}

/// A question that takes the answer in the person's own words.
fn asked_in_words(step: &Step) -> Option<&AskStep> {
    let Step::AskMeFirst(ask) = step else {
        return None;
    };
    let AskKind::Form { fields } = &ask.answer else {
        return None;
    };
    (fields.len() == 1 && fields[0].kind == FieldKind::Text).then_some(ask)
}

/// A **Stop** at the very end is as good as none.
fn without_an_end(steps: &[Step]) -> &[Step] {
    match steps {
        [all @ .., Step::Stop(_)] | all => all,
    }
}

/// A last line that only tells the person that it is done does no harm.
fn without_a_last_word(steps: &[Step]) -> &[Step] {
    match without_an_end(steps) {
        [all @ .., last] if all.len() > 1 && told(last).is_some() => all,
        all => all,
    }
}

fn hello(workflow: &Definition) -> Judged {
    let steps = without_an_end(&workflow.steps);
    let says = match steps {
        [one] => given(one, "chat.say", "text").is_some_and(|(text, _)| text.contains("hello")),
        _ => false,
    };
    if workflow.when != When::ByHand {
        return Err("it starts by itself".to_owned());
    }
    says.then_some(())
        .ok_or_else(|| format!("its steps are {}", kinds(steps)))
}

/// "say good, ask why and expand", after a yes.
fn good_why_and_expand(steps: &[Step]) -> Judged {
    let wrong = |what: &str| Err(format!("{what}: {}", kinds(steps)));
    let [good, why, ai, say] = without_an_end(steps) else {
        return wrong("after the yes there are other steps");
    };
    if !given(good, "chat.say", "text").is_some_and(|(text, _)| text.contains("good")) {
        return wrong("it does not say good");
    }
    let Some(why) = asked_in_words(why).filter(|ask| read(&ask.question).0.contains("why")) else {
        return wrong("it does not ask why in own words");
    };
    let reads = ["text", "question"]
        .iter()
        .filter_map(|input| given(ai, "ai.answer", input))
        .any(|(_, from)| from.contains(&&why.id));
    if !reads {
        return wrong("the AI does not read the answer");
    }
    match told(say) {
        Some((_, from)) if from.contains(&ai.id()) => Ok(()),
        _ => wrong("what the AI says is not said"),
    }
}

/// The question and its two paths.
fn okay(workflow: &Definition) -> Judged {
    let steps = &workflow.steps;
    let [first, Step::AskMeFirst(ask), Step::If(way)] = without_an_end(steps) else {
        return Err(format!("its steps are {}", kinds(steps)));
    };
    if !given(first, "chat.say", "text").is_some_and(|(text, _)| text.contains("hello")) {
        return Err("hello is gone".to_owned());
    }
    let yes_and_no = AskKind::Choice {
        options: vec!["Yes".to_owned(), "No".to_owned()],
    };
    let asks = read(&ask.question).0;
    if ask.answer != yes_and_no || !(asks.contains("ok") || asks.contains("okay")) {
        return Err(format!("it asks {:?}: {}", asks, kinds(steps)));
    }
    let is_yes = Comparison::Equals {
        value: Input::Value(Data::text("Yes")),
    };
    if way.left != Reference::new(ask.id.as_str(), ["choice"]) || way.test != is_yes {
        return Err(format!("the If looks at {:?} {:?}", way.left, way.test));
    }
    good_why_and_expand(&way.then)
}

/// The same with a question that ends the workflow on a no: no path is drawn, and it does
/// what was asked all the same.
fn okay_in_a_line(workflow: &Definition) -> Judged {
    match workflow.steps.as_slice() {
        [_, Step::AskMeFirst(ask), rest @ ..] if ask.answer == AskKind::Approval => {
            good_why_and_expand(rest)
        }
        steps => Err(format!("its steps are {}", kinds(steps))),
    }
}

fn water(workflow: &Definition) -> Judged {
    let at_three = When::AtATime {
        cadence: StartTime::Daily {
            hour: 15,
            minute: 0,
        },
    };
    if workflow.when != at_three {
        return Err(format!("it starts {:?}", workflow.when));
    }
    match without_an_end(&workflow.steps) {
        [one] if told(one).is_some_and(|(text, _)| text.contains("water")) => Ok(()),
        steps => Err(format!("its steps are {}", kinds(steps))),
    }
}

fn lunch(workflow: &Definition) -> Judged {
    if workflow.when != When::ByHand {
        return Err("it starts by itself".to_owned());
    }
    let steps = without_a_last_word(&workflow.steps);
    let [ask, note] = steps else {
        return Err(format!("its steps are {}", kinds(steps)));
    };
    let Some(ask) = asked_in_words(ask).filter(|ask| read(&ask.question).0.contains("lunch"))
    else {
        return Err(format!("it does not ask in own words: {}", kinds(steps)));
    };
    match given(note, "note.save", "text") {
        Some((_, from)) if from.contains(&&ask.id) => Ok(()),
        _ => Err(format!(
            "the note does not hold the answer: {}",
            kinds(steps)
        )),
    }
}

fn letter(workflow: &Definition) -> Judged {
    if workflow.when != When::ByHand {
        return Err("it starts by itself".to_owned());
    }
    let steps = without_an_end(&workflow.steps);
    let wrong = |what: &str| Err(format!("{what}: {}", kinds(steps)));
    let [read, asks, says] = steps else {
        return wrong("there are other steps");
    };
    if given(read, "files.read_text", "file").is_none_or(|(file, _)| file != "letter.txt") {
        return wrong("it does not read the file");
    }
    match (
        given(asks, "ai.answer", "question"),
        given(asks, "ai.answer", "text"),
    ) {
        (Some((words, none)), Some((_, from)))
            if !words.is_empty() && none.is_empty() && from == [read.id()] => {}
        _ => return wrong("the AI is not asked about what the file says"),
    }
    match told(says) {
        Some((_, from)) if from.contains(&asks.id()) => Ok(()),
        _ => wrong("nobody is told the answer"),
    }
}

/// A question, and something else to do for each answer.
fn eaten(workflow: &Definition) -> Judged {
    if workflow.when != When::ByHand {
        return Err("it starts by itself".to_owned());
    }
    let steps = &workflow.steps;
    let wrong = |what: &str| Err(format!("{what}: {}", kinds(steps)));
    let [Step::AskMeFirst(ask), Step::If(way)] = without_an_end(steps) else {
        return wrong("there are other steps");
    };
    if way.left != Reference::new(ask.id.as_str(), ["choice"]) {
        return wrong("the If looks at something else");
    }
    let is = |answer: &str| {
        way.test
            == Comparison::Equals {
                value: Input::Value(Data::text(answer)),
            }
    };
    let (yes, no) = match (is("Yes"), is("No")) {
        (true, _) => (&way.then, &way.otherwise),
        (_, true) => (&way.otherwise, &way.then),
        _ => return wrong("the If tests something else"),
    };
    match without_an_end(no) {
        [one] if told(one).is_some_and(|(text, _)| text.contains("eat")) => {}
        _ => return wrong("after a no it does not say to eat"),
    }
    let [what, note] = without_a_last_word(yes) else {
        return wrong("after a yes there are other steps");
    };
    let Some(what) = asked_in_words(what) else {
        return wrong("it does not ask what in own words");
    };
    match given(note, "note.save", "text") {
        Some((_, from)) if from.contains(&&what.id) => Ok(()),
        _ => wrong("the note does not hold the answer"),
    }
}

// ---------------------------------------------------------------------------
// Doing it
// ---------------------------------------------------------------------------

/// How a request became a workflow.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum How {
    /// A plan on its card came first.
    Card,
    /// It was built at once.
    AtOnce,
    /// The AI asked something, or only said something.
    OnlyWords,
}

impl How {
    const fn words(self) -> &'static str {
        match self {
            Self::Card => "card",
            Self::AtOnce => "at once",
            Self::OnlyWords => "only words",
        }
    }
}

/// The last thing the person reads.
pub(crate) fn reply(window: &Window) -> String {
    let last =
        window.state.messages.iter().rfind(|message| {
            message.role == MessageRole::Assistant && !message.text.trim().is_empty()
        });
    last.map_or_else(String::new, |message| message.text.replace('\n', " "))
}

/// Sends `words`, presses **Build it** when a card comes, and gives back the workflow that
/// is new.
async fn asks(
    chat: &Chat,
    window: &mut Window,
    words: &str,
) -> (How, Result<Option<WorkflowId>, String>) {
    let before: Vec<WorkflowId> = chat
        .workflows()
        .await
        .into_iter()
        .map(|row| row.id)
        .collect();
    let mut came = window.says_to_a_real_ai(chat, words).await;
    let mut how = How::AtOnce;
    if window.faces().last() == Some(&PlanFace::Waiting) {
        how = How::Card;
        let card = window.cards().pop().unwrap();
        let answers = vec![AssumptionAnswer::AsItWas; card.assumptions.len()];
        came = window.builds_with_a_real_ai(chat, answers).await;
    }
    let rows = chat.workflows().await;
    let new: Vec<WorkflowId> = rows
        .into_iter()
        .map(|row| row.id)
        .filter(|id| !before.contains(id))
        .collect();
    if new.is_empty() && how == How::AtOnce {
        how = How::OnlyWords;
    }
    let made = came.and_then(|()| match new.as_slice() {
        [] => Ok(None),
        [one] => Ok(Some(one.clone())),
        more => Err(format!("{} workflows were made", more.len())),
    });
    (how, made)
}

struct Row {
    task: &'static str,
    how: How,
    came: Judged,
    says: String,
    saved: String,
}

async fn once(
    task: &'static str,
    chat: &Chat,
    window: &mut Window,
    relay: &Relay,
) -> (Vec<Row>, usize) {
    let mut rows = Vec::new();
    let row = |how, came, says, saved| Row {
        task,
        how,
        came,
        says,
        saved,
    };
    let (words, judge): (&str, fn(&Definition) -> Judged) = match task {
        "okay" => (HELLO, hello),
        "water" => (WATER, water),
        "lunch" => (LUNCH, lunch),
        "eaten" => (EATEN, eaten),
        "letter" => (LETTER, letter),
        _ => {
            // No app that holds tasks is there. A card is right, and so is the question
            // where they are. A workflow that makes tasks up is not.
            let came = window.says_to_a_real_ai(chat, TASKS).await;
            let made = chat.workflows().await;
            let card = window.cards().pop();
            let how = if card.is_some() {
                How::Card
            } else if made.is_empty() {
                How::OnlyWords
            } else {
                How::AtOnce
            };
            let says = reply(window);
            let came = came.and_then(|()| match (&card, made.is_empty()) {
                (_, false) => Err("a workflow was made with no app for the tasks".to_owned()),
                (Some(card), true) => {
                    let lines = card.lines.join(" ").to_lowercase();
                    (lines.contains("monday") && lines.contains("task"))
                        .then_some(())
                        .ok_or_else(|| format!("the plan is {lines}"))
                }
                (None, true) => says
                    .contains('?')
                    .then_some(())
                    .ok_or_else(|| "it asked nothing".to_owned()),
            });
            let saved = card.map_or_else(String::new, |card| card.lines.join(" / "));
            rows.push(row(how, came, says, saved));
            return (rows, 0);
        }
    };
    let (how, made) = asks(chat, window, words).await;
    let id = match made {
        Ok(Some(id)) => id,
        Ok(None) => {
            let came = Err("no workflow was made".to_owned());
            rows.push(row(how, came, reply(window), String::new()));
            return (rows, 0);
        }
        Err(why) => {
            rows.push(row(how, Err(why), reply(window), String::new()));
            return (rows, 0);
        }
    };
    let view = chat.open(&id).await;
    let saved = view.definition.canonical_json();
    rows.push(row(how, judge(&view.definition), reply(window), saved));
    if task != "okay" {
        return (rows, 0);
    }
    let before = relay.so_far().await.len();
    // The workflow stands beside the chat now, with the mark on that says so.
    window.state.workflow_beside = Some((window.session(), id.clone()));
    let came = window.says_to_a_real_ai(chat, OKAY).await;
    let view = chat.open(&id).await;
    let came = came.and_then(|()| okay(&view.definition));
    let came = came.map_err(|why| match okay_in_a_line(&view.definition) {
        Ok(()) => format!("(right, with no paths) {why}"),
        Err(_) => why,
    });
    rows.push(Row {
        task: "okay, then",
        how: How::AtOnce,
        came,
        says: reply(window),
        saved: view.definition.canonical_json(),
    });
    (rows, before)
}

#[tokio::test]
#[ignore = "asks a real AI on this computer, which takes minutes and answers differently each time"]
async fn real_words_are_given_to_a_real_ai() {
    let model = set("SOVRA_LIVE_MODEL").unwrap_or_else(|| "qwen3-coder:30b".to_owned());
    let which =
        set("SOVRA_LIVE_TASKS").unwrap_or_else(|| "okay,tasks,water,lunch,eaten,letter".to_owned());
    let rounds: u128 = set("SOVRA_LIVE_ROUNDS")
        .and_then(|rounds| rounds.parse().ok())
        .unwrap_or(1);
    line(&format!("\n{model}, read from what is saved:\n"));
    line(
        "| Request | Round | How | Right | Calls | Sent | Read anew | Written | Seconds | What \
         is wrong | The reply |",
    );
    line("| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |");
    let mut counts: Vec<(&str, usize, usize)> = Vec::new();
    for task in ["okay", "tasks", "water", "lunch", "eaten", "letter"] {
        if !which.split(',').any(|name| name.trim() == task) {
            continue;
        }
        for round in 1..=rounds {
            let relay = Relay::never_read_before();
            let chat = Chat::start_with_a_real_ai(&model, PATIENCE, relay.url()).await;
            let mut window = Window::new(700 + round);
            let begun = std::time::Instant::now();
            let (rows, before) = once(task, &chat, &mut window, &relay).await;
            let took = begun.elapsed().as_secs();
            let went = relay.so_far().await;
            let mut kept = written(&went, before);
            let (first, second) = went.split_at(before);
            // With one request, everything is after `before`, which is 0.
            let mut costs = if rows.len() > 1 {
                vec![cost(second), cost(first)]
            } else {
                vec![cost(&went)]
            };
            for row in rows {
                let [calls, sent, read, wrote] = costs.pop().unwrap_or_default();
                line(&format!(
                    "| {} | {round} | {} | {} | {calls} | {sent} | {read} | {wrote} | {took} | {} | {} |",
                    row.task,
                    row.how.words(),
                    if row.came.is_ok() { "yes" } else { "NO" },
                    row.came.as_ref().err().map_or("", String::as_str),
                    row.says,
                ));
                let _ = writeln!(kept, "######## saved, {}\n{}", row.task, row.saved);
                let right = usize::from(row.came.is_ok());
                match counts.iter_mut().find(|(name, ..)| *name == row.task) {
                    Some((_, all, good)) => {
                        *all += 1;
                        *good += right;
                    }
                    None => counts.push((row.task, 1, right)),
                }
            }
            if let Some(folder) = set("SOVRA_LIVE_KEEP") {
                let path = std::path::Path::new(&folder).join(format!("{task}-{round}.txt"));
                std::fs::write(path, kept).unwrap();
            }
            chat.stop().await;
        }
    }
    for (task, all, right) in counts {
        line(&format!("{task}: {right} of {all} right"));
    }
}

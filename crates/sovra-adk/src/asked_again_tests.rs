use std::sync::Mutex;

use serde_json::{Value, json};

use super::*;
use crate::workflows::{Given, Writes};

/// Says one thing after the other, and keeps what it was asked.
struct Scripted {
    replies: Mutex<Vec<Reply>>,
    asked: Mutex<Vec<Vec<Content>>>,
    /// Whether the conversation was left out, each time it was asked.
    alone: Mutex<Vec<bool>>,
}

#[async_trait::async_trait]
impl Llm for Scripted {
    fn name(&self) -> &'static str {
        "scripted"
    }

    async fn generate_content(
        &self,
        mut request: LlmRequest,
        _stream: bool,
    ) -> adk_core::Result<LlmResponseStream> {
        let alone = crate::admission::is_without_conversation(&mut request)?;
        self.alone.lock().unwrap().push(alone);
        self.asked.lock().unwrap().push(request.contents);
        let parts = self.replies.lock().unwrap().remove(0).parts()?;
        Ok(given(vec![LlmResponse {
            content: Some(Content {
                role: "model".to_owned(),
                parts,
            }),
            turn_complete: true,
            ..LlmResponse::default()
        }]))
    }
}

enum Reply {
    Is(Part),
    /// The server could not read the call its model wrote.
    NotRead,
    Fails(adk_core::AdkError),
}

impl Reply {
    fn parts(self) -> adk_core::Result<Vec<Part>> {
        match self {
            Self::Is(part) => Ok(vec![part]),
            Self::NotRead => {
                let mut error =
                    adk_core::AdkError::model("XML syntax error on line 15: unexpected EOF");
                error.category = adk_core::ErrorCategory::Unavailable;
                Err(error)
            }
            Self::Fails(error) => Err(error),
        }
    }
}

fn says(text: &str) -> Reply {
    Reply::Is(Part::Text {
        text: text.to_owned(),
    })
}

fn call(name: &str) -> Reply {
    Reply::Is(Part::FunctionCall {
        name: name.to_owned(),
        args: json!({}),
        id: None,
        thought_signature: None,
    })
}

fn answer(tool: &str, response: Value) -> Content {
    Content {
        role: "function".to_owned(),
        parts: vec![Part::FunctionResponse {
            function_response: FunctionResponseData::new(tool, response),
            id: None,
            annotations: None,
        }],
    }
}

/// A message about a workflow that is short enough to be written again.
const CHANGES: Given = Given::ToChangeOne {
    short: true,
    writes: Writes::InOneCall,
};

fn person() -> Vec<Content> {
    vec![Content::new("user").with_text("Count the files and tell me.")]
}

struct Turn {
    model: Arc<Scripted>,
    llm: Arc<dyn Llm>,
}

impl Turn {
    fn new(given: Given, replies: Vec<Reply>) -> Self {
        Self::with(given, replies, Claims::Believed)
    }

    /// [`Self::new`], with an AI whose claims are checked.
    fn with(given: Given, replies: Vec<Reply>, claims: Claims) -> Self {
        let model = Arc::new(Scripted {
            replies: Mutex::new(replies),
            asked: Mutex::default(),
            alone: Mutex::default(),
        });
        let inner: Arc<dyn Llm> = Arc::clone(&model) as _;
        Self {
            model,
            llm: AskedAgain::wrap(inner, given.wanted().unwrap(), claims),
        }
    }

    /// What comes back: the word "call" and the name of the tool, or the words.
    fn next(&self, contents: Vec<Content>) -> String {
        let replied: adk_core::Result<Vec<LlmResponse>> = futures::executor::block_on(async {
            let request = LlmRequest::new("scripted", contents);
            let stream = self.llm.generate_content(request, true).await?;
            stream.collect::<Vec<_>>().await.into_iter().collect()
        });
        match replied {
            Ok(chunks) => {
                let called = parts(&chunks).find_map(|part| match part {
                    Part::FunctionCall { name, .. } => Some(format!("call {name}")),
                    _ => None,
                });
                called.unwrap_or_else(|| text_of(&chunks))
            }
            Err(error) => format!("error {}", error.message),
        }
    }

    fn times_asked(&self) -> usize {
        self.model.asked.lock().unwrap().len()
    }
}

const TO_PLAN: Given = Given::OnlyWorkflows {
    planning: Some(sovra_core::workflow_builder::PlanAsk::New),
    ask_again: true,
};

const TO_FILL: Given = Given::ToFillOne {
    empty: true,
    writes: Writes::InOneCall,
};
const TO_MAKE: Given = Given::ToMakeOne {
    writes: Writes::InOneCall,
};

#[test]
fn a_reply_without_the_call_is_asked_for_it_once_more_and_never_shown() {
    for (given, tool, first) in [
        (TO_PLAN, PLAN, says("There are 12 files.")),
        // A plan as text is no plan, whatever it asks at the end.
        (
            TO_PLAN,
            PLAN,
            says("1. Count\n2. Tell you\n\nShall I go on?"),
        ),
        (TO_PLAN, PLAN, says("")),
        (TO_PLAN, PLAN, Reply::NotRead),
        (TO_FILL, EDIT, says("I made the workflow.")),
        // The person has said yes already.
        (TO_FILL, EDIT, says("Shall I build it now?")),
        (TO_FILL, EDIT, Reply::NotRead),
        // The steps as text are no workflow.
        (TO_MAKE, EDIT, says("1. Say hello\n\nShall I make it?")),
        (TO_MAKE, EDIT, says("I made the workflow.")),
        (TO_MAKE, EDIT, says("")),
    ] {
        let turn = Turn::new(given, vec![first, call(tool)]);
        assert_eq!(turn.next(person()), format!("call {tool}"));
        let asked = turn.model.asked.lock().unwrap();
        assert_eq!(asked.len(), 2);
        // The person's words stay where they were, and Sovra's come after them.
        assert_eq!(asked[1][0], asked[0][0]);
        let roles: Vec<&str> = asked[1]
            .iter()
            .map(|content| content.role.as_str())
            .collect();
        assert_eq!(roles, ["user", "model", "user"]);
        assert!(json!(asked[1][2]).to_string().contains(tool));
    }
}

#[test]
fn what_needs_no_second_ask_is_left_as_it_is() {
    for (given, first, read) in [
        (TO_PLAN, call(PLAN), "call workflow_plan"),
        // It looks something up, and is not done.
        (TO_PLAN, call("workflow_actions"), "call workflow_actions"),
        (
            TO_PLAN,
            says("Which folder holds your invoices?"),
            "Which folder holds your invoices?",
        ),
        (TO_FILL, call(EDIT), "call workflow_edit"),
        (TO_MAKE, call(EDIT), "call workflow_edit"),
        (TO_MAKE, says("What should it do?"), "What should it do?"),
        // It has steps already, and may have all of them.
        (
            Given::ToFillOne {
                empty: false,
                writes: Writes::AfterLookingUp,
            },
            says("It is finished."),
            "It is finished.",
        ),
    ] {
        let turn = Turn::new(given, vec![first]);
        assert_eq!(turn.next(person()), read);
        assert_eq!(turn.times_asked(), 1);
    }
    // A key that is wrong stays wrong.
    let mut refused = adk_core::AdkError::model("no such key");
    refused.category = adk_core::ErrorCategory::Unauthorized;
    let turn = Turn::new(TO_PLAN, vec![Reply::Fails(refused)]);
    assert_eq!(turn.next(person()), "error no such key");
}

#[test]
fn a_call_that_was_made_ends_the_asking_and_a_refused_one_does_not() {
    let after = |result: &str| {
        let mut contents = person();
        contents.push(Content::new("model").with_text("…"));
        contents.push(answer(EDIT, json!({ "result": result })));
        contents
    };
    let turn = Turn::new(TO_FILL, vec![says("It has two steps, and it is off.")]);
    assert_eq!(
        turn.next(after("applied")),
        "It has two steps, and it is off."
    );
    assert_eq!(turn.times_asked(), 1);

    // A workflow was changed in place of a plan for a new one.
    let turn = Turn::new(TO_PLAN, vec![says("It says hello now.")]);
    assert_eq!(turn.next(after("applied")), "It says hello now.");

    let turn = Turn::new(TO_FILL, vec![says("Please finish it by hand."), call(EDIT)]);
    assert_eq!(turn.next(after("refused")), "call workflow_edit");
    let asked = turn.model.asked.lock().unwrap();
    assert!(json!(asked[1].last()).to_string().contains("was refused"));
}

/// Regression: "count the files and tell me" became one step that counts, and the words
/// "it will let you know how many there are".
#[test]
fn a_build_that_falls_short_of_its_plan_is_asked_for_the_rest_once() {
    const SAID: &str = "It will let you know how many files there are.";
    let short = || {
        let mut contents = person();
        contents.push(Content::new("model").with_text("…"));
        let told = json!({ "result": "applied", (LOOK_AGAIN): true });
        contents.push(answer(EDIT, told));
        contents
    };
    // It adds the step that is missing.
    let turn = Turn::new(TO_FILL, vec![says(SAID), call(EDIT)]);
    assert_eq!(turn.next(short()), "call workflow_edit");
    {
        let asked = turn.model.asked.lock().unwrap();
        let [.., said, more] = asked[1].as_slice() else {
            panic!("{asked:#?}");
        };
        assert!(json!(said).to_string().contains(SAID));
        assert!(json!(more).to_string().contains("no step"), "{more:?}");
    }
    // It adds it by itself, and is not asked.
    let turn = Turn::new(TO_FILL, vec![call(EDIT)]);
    assert_eq!(turn.next(short()), "call workflow_edit");
    assert_eq!(turn.times_asked(), 1);
    // Every line is done, or the question was in vain: the first reply is the reply.
    for second in [
        says("Step 1 does all of it."),
        Reply::NotRead,
        Reply::Fails(adk_core::AdkError::model("gone")),
    ] {
        let turn = Turn::new(TO_FILL, vec![says(SAID), second]);
        assert_eq!(turn.next(short()), SAID);
        assert_eq!(turn.times_asked(), 2);
    }
}

#[test]
fn a_turn_is_asked_once_more_and_not_again() {
    let mut refused = person();
    refused.push(Content::new("model").with_text("…"));
    refused.push(answer(PLAN, json!({ "result": "refused" })));
    let turn = Turn::new(
        TO_PLAN,
        vec![
            says("There are 12 files."),
            call(PLAN),
            says("I cannot do that."),
            // The next message of the person begins another turn.
            says("There are 12 files."),
            call(PLAN),
        ],
    );
    assert_eq!(turn.next(person()), "call workflow_plan");
    assert_eq!(turn.next(refused), "I cannot do that.");
    assert_eq!(turn.times_asked(), 3);
    assert_eq!(turn.next(person()), "call workflow_plan");
}

/// Seen live with `qwen2.5-coder:7b`: the answer of a tool, read out again.
#[test]
fn what_was_meant_for_a_tool_is_never_shown_to_the_person() {
    let echo = "<tool_response>{\"steps\":[{\"to\":\"Wait\"}]}</tool_response>";
    for (given, second, read) in [
        (TO_PLAN, echo, "I could not put this into a plan."),
        (TO_PLAN, " ", "I could not put this into a plan."),
        (
            TO_FILL,
            "```json\n{}\n```",
            "I could not write the steps of this workflow.",
        ),
        (
            TO_PLAN,
            "A workflow cannot call you.",
            "A workflow cannot call you.",
        ),
    ] {
        let turn = Turn::new(given, vec![says(echo), says(second)]);
        assert_eq!(turn.next(person()), read);
        assert_eq!(turn.times_asked(), 2);
    }
}

/// Seen live with `qwen2.5-coder:7b`: it wrote one step and nothing around it, and when it
/// was asked once more, that the change is made.
#[test]
fn a_step_alone_changes_nothing_and_the_person_is_not_told_that_it_did() {
    let last = |said: &str, second: &str| {
        let step = "{\"ask\":\"Is the number right?\"}";
        let turn = Turn::new(CHANGES, vec![says(step), says(second)]);
        turn.next(vec![Content::new("user").with_text(said)])
    };
    for claims in [
        "Understood. The workflow now asks you first.",
        "I'll make the requested change now. The workflow will:\n\n- Ask you if the number is \
         right.\n- Show a notification.\n\nIs this correct?",
    ] {
        assert_eq!(
            last("Ask me first.", claims),
            "I could not make this change to the workflow."
        );
    }
    // A question of its own is for the person, and so is the answer to theirs.
    for (said, second) in [
        ("Ask me first.", "Which number do you mean?"),
        ("Does it ask me first?", "No, it does not."),
    ] {
        assert_eq!(last(said, second), second);
    }
}

/// Seen live with `qwen2.5-coder:7b`: "Ask me if the number is right before it shows the
/// notification" was answered with the question alone. Being asked first is what a workflow
/// promises, so the step is asked for once more, in its place among the others.
#[test]
fn a_step_that_comes_alone_is_asked_for_in_its_place() {
    let step = "{\"ask\":\"Is the number of invoices correct?\"}";
    let told = |given: Given, said: &str, first: &str| {
        let turn = Turn::new(given, vec![says(first), call(EDIT)]);
        let message = vec![Content::new("user").with_text(said)];
        assert_eq!(turn.next(message), "call workflow_edit");
        let asked = turn.model.asked.lock().unwrap();
        json!(asked[1].last()).to_string()
    };
    let wish = "Ask me if the number is right before it shows the notification.";
    let in_place = "with every step of the workflow in it";
    assert!(told(CHANGES, wish, step).contains(in_place));
    // Of a long workflow only the changes are sent, a question may need no change, and
    // half a call is no step.
    let long = Given::ToChangeOne {
        short: false,
        writes: Writes::AfterLookingUp,
    };
    for (given, said, first) in [
        (long, wish, step),
        (CHANGES, "Does it ask me first?", step),
        (CHANGES, wish, "{\"steps\":[{\"ask\":"),
    ] {
        let said = told(given, said, first);
        assert!(
            said.contains("that was no call") && !said.contains(in_place),
            "{said}"
        );
    }
}

/// Seen live with `qwen2.5-coder:7b` and `qwen3-coder:30b`: after replies of its own like
/// "The workflow now …" it said that again when the person asked for a change, and
/// changed nothing.
#[test]
fn a_change_an_ai_only_says_it_made_is_asked_for_by_itself() {
    let claims = "The workflow now starts every Monday at 10:00.";
    let asks = |said: &str| vec![Content::new("user").with_text(said)];
    let monday = "Start it every Monday at ten.";
    for checks in [Claims::Replaced, Claims::Checked] {
        let turn = |replies: Vec<Reply>| Turn::with(CHANGES, replies, checks);
        let asked = turn(vec![says(claims), call(EDIT)]);
        assert_eq!(asked.next(asks(monday)), "call workflow_edit");
        // It is the same request without the conversation, and nothing is added to it.
        assert_eq!(*asked.model.alone.lock().unwrap(), [false, true]);
        let asked = asked.model.asked.lock().unwrap();
        assert_eq!(json!(asked[0]), json!(asked[1]));

        // There was nothing to change. Without its earlier replies before it a small AI
        // says what is true, and a larger one may have needed them.
        let left = turn(vec![says(claims), says("Understood.")]);
        let read = match checks {
            Claims::Replaced => "Understood.",
            Claims::Believed | Claims::Checked => claims,
        };
        assert_eq!(left.next(asks("Never mind, leave it.")), read);
        // When there is nothing to read in that, the first reply stands.
        for second in [says(" "), says("{\"steps\":[]}"), Reply::NotRead] {
            assert_eq!(turn(vec![says(claims), second]).next(asks(monday)), claims);
        }

        // A question has nothing to call, and a workflow that was changed in this reply
        // is only told about.
        let mut changed = asks(monday);
        changed.push(Content::new("model").with_text("…"));
        changed.push(answer(EDIT, json!({ "result": "applied" })));
        for contents in [asks("When does it start?"), changed] {
            let once = turn(vec![says(claims)]);
            assert_eq!(once.next(contents), claims);
            assert_eq!(once.times_asked(), 1);
        }
        // Carry on: every step may be there already.
        let filled = Given::ToFillOne {
            empty: false,
            writes: Writes::AfterLookingUp,
        };
        let once = Turn::with(filled, vec![says(claims)], checks);
        assert_eq!(once.next(asks("Build it")), claims);
    }
}

/// Another request costs money at a provider, and nobody saw one of its AIs do this.
#[test]
fn only_an_ai_on_the_persons_computer_or_a_small_one_is_asked_whether_it_changed_anything() {
    use sovra_core::models::ProviderKind;
    let of = |authentication, size: &str| {
        let mut connection = ModelConnection::new("local", ProviderKind::Ollama);
        connection.authentication = authentication;
        let model = ModelInfo {
            parameter_size: Some(size.into()),
            ..Default::default()
        };
        Claims::of(&connection, &model)
    };
    assert_eq!(of(Authentication::None, "7.6B"), Claims::Replaced);
    assert_eq!(of(Authentication::None, "30.5B"), Claims::Checked);
    assert_eq!(of(Authentication::Bearer, "7.6B"), Claims::Replaced);
    assert_eq!(of(Authentication::Bearer, "480B"), Claims::Believed);

    let claims = "The workflow now starts every Monday at 10:00.";
    let turn = Turn::new(CHANGES, vec![says(claims)]);
    let monday = Content::new("user").with_text("Start it every Monday at ten.");
    assert_eq!(turn.next(vec![monday]), claims);
    assert_eq!(turn.times_asked(), 1);
}

/// The plan is on its card, or the workflow stands beside the chat.
#[test]
fn words_of_sovras_own_end_a_reply_without_another_question_to_the_ai() {
    let answered = |tool: &str, response: Value| {
        let model = Arc::new(Scripted {
            replies: Mutex::new(vec![says("From the AI.")]),
            asked: Mutex::default(),
            alone: Mutex::default(),
        });
        let turn = Turn {
            llm: SaidBySovra::wrap(Arc::clone(&model) as _, UntilThen::Dropped),
            model,
        };
        let mut contents = person();
        contents.push(answer(tool, response));
        (turn.next(contents), turn.times_asked())
    };
    let done = json!({ "result": "applied", CLOSING: "It is made." });
    assert_eq!(answered(EDIT, done.clone()), ("It is made.".into(), 0));
    assert_eq!(answered(PLAN, done.clone()), ("It is made.".into(), 0));
    // Only the workflow tools can say so.
    assert_eq!(answered("read_page", done), ("From the AI.".into(), 1));
    let open = json!({ "result": "applied" });
    assert_eq!(answered(EDIT, open), ("From the AI.".into(), 1));
}

/// Seen live with `qwen3-coder:30b`: it said that the question leads two ways, and nothing
/// in the workflow did.
#[test]
fn what_the_ai_says_of_a_change_is_not_shown_but_for_a_question_only_the_person_can_answer() {
    let after = |answers: Vec<Value>, reply: Reply| {
        let model = Arc::new(Scripted {
            replies: Mutex::new(vec![reply]),
            asked: Mutex::default(),
            alone: Mutex::default(),
        });
        let turn = Turn {
            llm: SaidBySovra::wrap(Arc::clone(&model) as _, UntilThen::Dropped),
            model,
        };
        let mut contents = person();
        contents.extend(answers.into_iter().map(|one| answer(EDIT, one)));
        turn.next(contents)
    };
    let made = |says: &str| json!({ "result": "applied", "changed": true, SOVRA_SAYS: says });
    let refused = json!({ "result": "refused", "changed": false });
    let claims = "Done! If you say yes it asks \"Why?\" and expands on it.";
    assert_eq!(after(vec![made("It asks.")], says(claims)), "It asks.");
    assert_eq!(
        after(
            vec![made("It asks.")],
            says("It branches now. What should happen after a no?")
        ),
        "It asks. What should happen after a no?"
    );
    // The last change counts, and one that was refused after it is no secret.
    assert_eq!(
        after(vec![made("One."), made("Two.")], says(claims)),
        "Two."
    );
    assert_eq!(
        after(vec![refused.clone(), made("Two.")], says(claims)),
        "Two."
    );
    assert_eq!(
        after(vec![made("One."), refused.clone()], says(claims)),
        "One. I could not make the rest of the change."
    );
    // What is still blank is asked for already.
    let mut blank = made("Still for you to fill in: \"Which folder?\".");
    blank["quoted"] = json!({ "still_blank": [{ "ask": "Which folder?" }] });
    assert_eq!(
        after(vec![blank], says("Which folder is it?")),
        "Still for you to fill in: \"Which folder?\"."
    );
    // It goes on by itself, and where nothing was changed its words are the reply.
    assert_eq!(after(vec![made("One.")], call(EDIT)), "call workflow_edit");
    assert_eq!(after(vec![refused], says("I cannot.")), "I cannot.");
    assert_eq!(after(Vec::new(), says("It counts.")), "It counts.");
}

/// "I have made it so" beside a call that is then refused would stay on the screen.
#[test]
fn words_beside_a_call_are_not_shown() {
    let beside = Part::Text {
        text: "I have made it.".into(),
    };
    let calls_it = Part::FunctionCall {
        name: EDIT.into(),
        args: json!({}),
        id: None,
        thought_signature: None,
    };
    let chunk = |parts: Vec<Part>, partial| LlmResponse {
        content: Some(Content {
            role: "model".into(),
            parts,
        }),
        partial,
        ..LlmResponse::default()
    };
    let left = only_calls(vec![
        chunk(vec![beside.clone()], true),
        chunk(vec![beside, calls_it.clone()], false),
    ]);
    assert_eq!(left.len(), 1);
    assert_eq!(parts(&left).collect::<Vec<_>>(), [&calls_it]);
}

/// Seen live with `qwen2.5-coder:7b`: asked to put a question before the notification of
/// the open workflow, it wrote the step alone, and no call.
#[test]
fn a_step_that_is_no_call_is_asked_for_once_more_where_words_would_do() {
    let step = "{\"ask\":\"Is the number { list.count} correct?\"}";
    let turn = Turn::new(CHANGES, vec![says(step), call(EDIT)]);
    assert_eq!(turn.next(person()), "call workflow_edit");
    let asked = turn.model.asked.lock().unwrap();
    assert!(json!(asked[1].last()).to_string().contains(EDIT));
    drop(asked);
    // It was only asked something, and says so on the second ask.
    let turn = Turn::new(CHANGES, vec![says(step), says("It counts your invoices.")]);
    let question = || vec![Content::new("user").with_text("What does it do?")];
    assert_eq!(turn.next(question()), "It counts your invoices.");
    // Words that answer a question are never asked about.
    let turn = Turn::new(CHANGES, vec![says("It counts your invoices.")]);
    assert_eq!(turn.next(question()), "It counts your invoices.");
    assert_eq!(turn.times_asked(), 1);
    let turn = Turn::new(CHANGES, vec![says(step), says(step)]);
    assert_eq!(
        turn.next(person()),
        "I could not make this change to the workflow."
    );
}

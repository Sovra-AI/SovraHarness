//! The tools that let a chat build, read and change a screen: an interface made for
//! one person, shown inside Sovra. The runtime's [`ScreenMaker`] does the work; these
//! tools only translate between it and the model, in words the model can act on.

use std::sync::Arc;

use adk_core::{Tool, ToolContext};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use sovra_core::screens::{
    SCREEN_GUIDE, ScreenBuilt, ScreenChange, ScreenCheck, ScreenDraft, ScreenMaker,
};

pub(crate) const BUILD: &str = "build_screen";
pub(crate) const CHANGE: &str = "change_screen";
pub(crate) const READ: &str = "read_screen";

impl crate::AdkHarness {
    /// Adds the screen tools when this model already has tools it can call.
    pub fn with_screens(&self, maker: &Arc<dyn ScreenMaker>) -> Result<Self, crate::Error> {
        if self.base_tools.is_empty() {
            return Ok(self.clone());
        }
        let mut tools = self.base_tools.clone();
        tools.retain(|tool| !matches!(tool.name(), BUILD | CHANGE | READ));
        for job in [Job::Build, Job::Change, Job::Read] {
            tools.push(Arc::new(ScreenTool {
                maker: Arc::clone(maker),
                job,
            }));
        }
        self.rebuild(self.base_instruction.clone(), tools)
    }
}

#[derive(Clone, Copy)]
enum Job {
    Build,
    Change,
    Read,
}

struct ScreenTool {
    maker: Arc<dyn ScreenMaker>,
    job: Job,
}

fn parse<T: DeserializeOwned>(args: Value) -> Result<T, String> {
    serde_json::from_value(args).map_err(|error| {
        format!("The details could not be read: {error}. Correct them and call this tool again.")
    })
}

/// What the model is told. A screen that did not run is never reported as working.
fn built(result: Result<ScreenBuilt, String>) -> Value {
    let built = match result {
        Ok(built) => built,
        // Not "error": the model corrects itself and tries again, and the person's
        // step list would show a failure that never reached them.
        Err(message) => {
            return json!({ "shown": false, "state": "not_done", "next": message });
        }
    };
    let (state, next) = match built.outcome {
        ScreenCheck::Working => (
            "working",
            json!("It is open beside the chat. Say in one or two plain sentences what it shows."),
        ),
        ScreenCheck::Problems(problems) => {
            return json!({ "screen": built.id, "title": built.title, "state": "broken", "problems": problems,
                "next": "Fix these with change_screen before replying." });
        }
        ScreenCheck::WaitingForPermission => (
            "waiting_for_permission",
            json!(
                "It is ready. Ask the person to press Allow on the screen so it can show their information. Do not say it works yet."
            ),
        ),
        ScreenCheck::NotSeen => (
            "not_checked",
            json!(
                "It is saved but has not been opened, so it is not known to work. Say it is ready to open."
            ),
        ),
    };
    json!({ "screen": built.id, "title": built.title, "state": state, "next": next })
}

fn data_schema() -> Value {
    json!({ "type": "array", "description": "The connected tools it uses. Leave out when it needs none.", "items": {
        "type": "object", "required": ["name", "tool"], "properties": {
            "name": { "type": "string", "description": "What script calls it in sovra.data(name): lowercase letters, digits, _." },
            "tool": { "type": "string", "description": "Exact name of a connected tool in your tool list." },
            "label": { "type": "string", "description": "Plain words for the person, like \"Your open cases\"." },
            "arguments": { "type": "object", "description": "Details always sent to the tool." }
        } } })
}

#[async_trait::async_trait]
impl Tool for ScreenTool {
    fn name(&self) -> &str {
        match self.job {
            Job::Build => BUILD,
            Job::Change => CHANGE,
            Job::Read => READ,
        }
    }

    fn description(&self) -> &str {
        match self.job {
            Job::Build => {
                "Make a live screen inside Sovra for this person: a dashboard, board, tracker, form or calculator, over their connected services or their own entries. Use it when they ask to see, track or work with something on a screen of their own, not for a website or a document. Call read_screen first if you have not read the guide in this conversation."
            }
            Job::Change => {
                "Change or fix a screen that exists. Always use this, never save_artifact or a new screen, when the person asks for a change to their screen or says it is not working. Read it first with read_screen, then send small exact edits, or a whole new html, css or script. Earlier versions are kept."
            }
            Job::Read => {
                "Get the guide to writing screens and, when one exists, the current source of a screen by id or title. Leave `screen` empty for the one open in this chat."
            }
        }
    }

    fn parameters_schema(&self) -> Option<Value> {
        let part = |what: &str| json!({ "type": "string", "description": what });
        Some(match self.job {
            Job::Build => {
                json!({ "type": "object", "required": ["title", "html", "script"], "properties": {
                "title": part("A short plain name, like \"My open cases\"."),
                "summary": part("One plain sentence: what it shows."),
                "html": part("The body's markup, without scripts."),
                "css": part("Only what the built-in look lacks."),
                "script": part("Runs after the page loads; await works at the top."),
                "data": data_schema()
            } })
            }
            Job::Change => json!({ "type": "object", "properties": {
                "screen": part("Its id or title; empty for the open one."),
                "title": part("A new name, only when asked."),
                "summary": part("A new one-sentence description."),
                "edits": { "type": "array", "items": { "type": "object", "required": ["part", "find", "replace"], "properties": {
                    "part": { "type": "string", "enum": ["html", "css", "script"] },
                    "find": part("Exact current text, found once. Empty adds at the end."),
                    "replace": part("What takes its place.")
                } } },
                "html": part("Replaces all the html."),
                "css": part("Replaces all the css."),
                "script": part("Replaces all the script."),
                "data": data_schema()
            } }),
            Job::Read => json!({ "type": "object", "properties": {
                "screen": part("Its id or title; empty for the open one.")
            } }),
        })
    }

    async fn execute(&self, ctx: Arc<dyn ToolContext>, args: Value) -> adk_core::Result<Value> {
        let session = ctx.session_id();
        Ok(match self.job {
            Job::Build => match parse::<ScreenDraft>(args) {
                Ok(draft) => built(self.maker.build(session, draft).await),
                Err(message) => built(Err(message)),
            },
            Job::Change => match parse::<ScreenChange>(args) {
                Ok(change) => built(self.maker.change(session, change).await),
                Err(message) => built(Err(message)),
            },
            Job::Read => {
                let which = args
                    .get("screen")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                match self.maker.read(session, which).await {
                    Ok((id, title, spec)) => {
                        json!({ "guide": SCREEN_GUIDE, "screen": id, "title": title, "source": spec })
                    }
                    Err(message) => {
                        json!({ "guide": SCREEN_GUIDE, "screen": Value::Null, "note": message })
                    }
                }
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn outcome(outcome: ScreenCheck) -> Value {
        built(Ok(ScreenBuilt {
            id: "a".into(),
            title: "Cases".into(),
            outcome,
        }))
    }

    #[test]
    fn only_a_screen_that_ran_is_called_working() {
        assert_eq!(outcome(ScreenCheck::Working)["state"], "working");
        assert_eq!(outcome(ScreenCheck::NotSeen)["state"], "not_checked");
        assert_eq!(
            outcome(ScreenCheck::WaitingForPermission)["state"],
            "waiting_for_permission"
        );
        let broken = outcome(ScreenCheck::Problems(vec!["x is not defined".into()]));
        assert_eq!(broken["state"], "broken");
        assert_eq!(broken["problems"][0], "x is not defined");
        let refused = built(Err("no".into()));
        assert_eq!(
            (&refused["shown"], &refused["next"]),
            (&json!(false), &json!("no"))
        );
    }

    #[test]
    fn a_model_is_told_what_was_wrong_with_its_call() {
        let message = parse::<ScreenDraft>(json!({ "html": "<p>" })).expect_err("no title");
        assert!(message.contains("title"));
    }
}

//! On-demand skill instructions exposed through the actual ADK tool boundary.

use std::sync::Arc;

use adk_core::{Tool, ToolContext};
use serde_json::{Value, json};
use sovra_core::skills::{Skill, SkillCatalog};

#[derive(Clone)]
pub(super) struct LoadSkill {
    catalog: Arc<SkillCatalog>,
    available: Vec<String>,
    /// The skill the person picked for this turn. Its own files stay readable, also
    /// when it is one that only runs when picked.
    picked: Option<String>,
    pub(super) resources: Option<Arc<dyn sovra_core::skills::SkillResources>>,
}

impl LoadSkill {
    pub(super) fn new(catalog: Arc<SkillCatalog>, available: Vec<String>) -> Self {
        Self {
            catalog,
            available,
            picked: None,
            resources: None,
        }
    }

    /// The same loader for a turn in which the person picked `skill`.
    pub(super) fn for_picked(&self, skill: &Skill) -> Self {
        Self {
            picked: Some(skill.name.clone()),
            ..self.clone()
        }
    }

    fn supports(&self, skill: &Skill) -> bool {
        skill.open_to_the_model(&self.available)
            || (self.picked.as_ref() == Some(&skill.name) && skill.runnable_with(&self.available))
    }

    /// Why the model cannot have `name`. A skill the person picks themselves is said to be
    /// one, so that the reply can tell them how to start it.
    fn refusal(&self, name: &str) -> Value {
        match self.catalog.find(name) {
            Some(skill) if skill.enabled && skill.only_when_picked() => json!({"error": format!(
                "The person starts this skill themselves and you cannot open it. If they asked for it, tell them to send /{} followed by their request.",
                skill.name
            )}),
            Some(_) | None => {
                json!({"error":"This skill is unavailable with the current tools. Omit name to list available skills."})
            }
        }
    }

    fn response(&self, args: &Value) -> Value {
        if !args.is_object() {
            return json!({"error":"Skill arguments must be an object."});
        }
        match args.get("name") {
            None => {
                let query = match args.get("query") {
                    None => "",
                    Some(Value::String(query)) if query.len() <= 256 => query,
                    Some(_) => {
                        return json!({"error":"query must be a string of at most 256 bytes."});
                    }
                };
                let offset = match offset(args) {
                    Ok(offset) => offset,
                    Err(error) => return error,
                };
                let matches: Vec<_> = self
                    .catalog
                    .search(query)
                    .into_iter()
                    .filter(|skill| self.supports(skill))
                    .collect();
                let next = offset.saturating_add(16);
                json!({"skills": matches.iter().skip(offset).take(16)
                    .map(|skill| json!({"name":skill.name,"description":skill.description})).collect::<Vec<_>>(),
                    "total":matches.len(),"next_offset":(next < matches.len()).then_some(next)})
            }
            Some(Value::String(name)) => {
                match self.catalog.find(name).filter(|skill| self.supports(skill)) {
                    Some(skill) => json!({"name":skill.name,"procedure":skill.applied_block()}),
                    None => self.refusal(name),
                }
            }
            Some(_) => json!({"error":"name must be a string, or omitted to list skills."}),
        }
    }
}

#[async_trait::async_trait]
impl Tool for LoadSkill {
    fn is_read_only(&self) -> bool {
        true
    }
    fn is_concurrency_safe(&self) -> bool {
        true
    }
    fn name(&self) -> &'static str {
        "load_skill"
    }
    fn description(&self) -> &'static str {
        "Discover available skill procedures (omit name), or load a named skill's instructions. Skills never grant additional tools or permissions."
    }
    fn parameters_schema(&self) -> Option<Value> {
        Some(json!({"type":"object","properties":{
                "name":{"type":"string","description":"Skill name or alias; omit to discover available skills."},
                "query":{"type":"string","description":"Optional catalogue search."},
                "resource":{"type":"string","description":"Relative UTF-8 resource path within an installed skill; requires name."},
                "offset":{"type":"integer","minimum":0,"description":"Continuation offset: catalogue entry number, or byte offset for resource text."}
            },"additionalProperties":false}))
    }
    async fn execute(&self, _: Arc<dyn ToolContext>, args: Value) -> adk_core::Result<Value> {
        if let Some(path) = args.get("resource") {
            let Some((name, path)) = args.get("name").and_then(Value::as_str).zip(path.as_str())
            else {
                return Ok(
                    json!({"error":"Resource reads require a skill name and a relative resource path."}),
                );
            };
            let Some(skill) = self
                .catalog
                .find(name)
                .filter(|skill| self.supports(skill) && !skill.builtin)
            else {
                return Ok(self.refusal(name));
            };
            let Some(reader) = &self.resources else {
                return Ok(json!({"error":"Skill resources are unavailable in this session."}));
            };
            return Ok(match reader.read(skill.name.clone(), path.into()).await {
                Ok(text) => {
                    let start = match offset(&args) {
                        Ok(offset) => offset,
                        Err(error) => return Ok(error),
                    };
                    if start > text.len() || !text.is_char_boundary(start) {
                        return Ok(
                            json!({"error":"Use a resource byte offset returned by next_offset."}),
                        );
                    }
                    let end =
                        text.floor_char_boundary(start.saturating_add(16_000).min(text.len()));
                    json!({"skill":skill.name,"resource":path,"text":&text[start..end],"next_offset":(end < text.len()).then_some(end)})
                }
                Err(error) => json!({"error":error.to_string()}),
            });
        }
        Ok(self.response(&args))
    }
}

fn offset(args: &Value) -> Result<usize, Value> {
    match args.get("offset") {
        None => Ok(0),
        Some(value) => value
            .as_u64()
            .and_then(|value| usize::try_from(value).ok())
            .ok_or_else(|| json!({"error":"offset must be a nonnegative integer."})),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use adk_core::{Content, FinishReason, Llm, LlmRequest, LlmResponse, LlmResponseStream, Part};
    use std::sync::Mutex;

    /// Loads a skill only when the standing guide offers it, then answers.
    #[derive(Default)]
    struct ChoosingModel {
        prompts: Mutex<Vec<String>>,
        procedure: Mutex<Option<String>>,
    }

    #[async_trait::async_trait]
    impl Llm for ChoosingModel {
        fn name(&self) -> &'static str {
            "skill-choice-test"
        }
        async fn generate_content(
            &self,
            request: LlmRequest,
            _: bool,
        ) -> adk_core::Result<LlmResponseStream> {
            let seen = format!("{:?}{:?}", request.contents, request.config);
            let loaded = request
                .contents
                .iter()
                .flat_map(|content| &content.parts)
                .find_map(|part| match part {
                    Part::FunctionResponse {
                        function_response, ..
                    } => function_response.response["procedure"]
                        .as_str()
                        .map(str::to_owned),
                    _ => None,
                });
            let offered = seen.contains("\\\"name\\\":\\\"meal-plan\\\"");
            self.prompts.lock().unwrap().push(seen);
            let part = match loaded {
                Some(procedure) => {
                    *self.procedure.lock().unwrap() = Some(procedure);
                    Part::Text {
                        text: "Here is the plan.".into(),
                    }
                }
                None if offered => Part::FunctionCall {
                    name: "load_skill".into(),
                    args: json!({"name":"meal-plan"}),
                    id: Some("choose".into()),
                    thought_signature: None,
                },
                None => Part::Text {
                    text: "Hello!".into(),
                },
            };
            let response = LlmResponse {
                content: Some(Content {
                    role: "model".into(),
                    parts: vec![part],
                }),
                finish_reason: Some(FinishReason::Stop),
                partial: false,
                turn_complete: true,
                ..LlmResponse::default()
            };
            Ok(Box::pin(futures::stream::once(async move { Ok(response) })))
        }
    }

    /// Does its work through a tool, then ends the turn without a word, as some
    /// models do; it only explains itself when asked for the wrap-up.
    #[derive(Default)]
    struct SilentWorker {
        calls: Mutex<usize>,
    }

    #[async_trait::async_trait]
    impl Llm for SilentWorker {
        fn name(&self) -> &'static str {
            "silent-worker-test"
        }
        async fn generate_content(
            &self,
            request: LlmRequest,
            _: bool,
        ) -> adk_core::Result<LlmResponseStream> {
            *self.calls.lock().unwrap() += 1;
            let last = request
                .contents
                .last()
                .map(|content| format!("{content:?}"));
            let asked_to_wrap_up = last
                .as_deref()
                .is_some_and(|text| text.contains("did not tell me anything"));
            let worked = request
                .contents
                .iter()
                .flat_map(|c| &c.parts)
                .any(|part| matches!(part, Part::FunctionResponse { .. }));
            let part = if asked_to_wrap_up {
                Part::Text {
                    text: "Your plan is ready. Next, ask me to add a shopping list.".into(),
                }
            } else if worked {
                Part::Text {
                    text: String::new(),
                }
            } else {
                Part::FunctionCall {
                    name: "load_skill".into(),
                    args: json!({"name":"meal-plan"}),
                    id: Some("work".into()),
                    thought_signature: None,
                }
            };
            let response = LlmResponse {
                content: Some(Content {
                    role: "model".into(),
                    parts: vec![part],
                }),
                finish_reason: Some(FinishReason::Stop),
                partial: false,
                turn_complete: true,
                ..LlmResponse::default()
            };
            Ok(Box::pin(futures::stream::once(async move { Ok(response) })))
        }
    }

    /// Regression: a pool setup ran its commands and ended with no reply, leaving the
    /// person with tool cards and no idea what to do next.
    #[test]
    fn a_turn_that_works_in_silence_still_ends_with_what_happened_and_what_next() {
        tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .unwrap()
            .block_on(async {
                let model = Arc::new(SilentWorker::default());
                let harness = crate::AdkHarness::with_llm_and_tools(
                    &crate::AgentConfig::default(),
                    model.clone(),
                    Vec::new(),
                )
                .unwrap()
                .with_skill_catalog(catalog_with_meal_plan())
                .unwrap();
                let (events, received) = async_channel::unbounded();
                harness
                    .run_prompt("silent", "Plan dinners for next week", &events)
                    .await;
                let mut reply = String::new();
                let mut completed = 0;
                while let Ok(event) = received.try_recv() {
                    match event {
                        sovra_core::Event::AgentChunk { text, .. } => reply.push_str(&text),
                        sovra_core::Event::AgentCompleted { .. } => completed += 1,
                        _ => {}
                    }
                }
                assert_eq!(
                    reply,
                    "Your plan is ready. Next, ask me to add a shopping list."
                );
                assert_eq!(completed, 1, "the wrap-up belongs to the same reply");
                assert_eq!(*model.calls.lock().unwrap(), 3, "asked once, not in a loop");
            });
    }

    /// Calls `load_skill` with each of `asks` in turn, and keeps every answer.
    struct AskingModel {
        asks: Vec<Value>,
        answers: Mutex<Vec<Value>>,
    }

    #[async_trait::async_trait]
    impl Llm for AskingModel {
        fn name(&self) -> &'static str {
            "skill-asking-test"
        }
        async fn generate_content(
            &self,
            request: LlmRequest,
            _: bool,
        ) -> adk_core::Result<LlmResponseStream> {
            let answers: Vec<Value> = request
                .contents
                .iter()
                .flat_map(|content| &content.parts)
                .filter_map(|part| match part {
                    Part::FunctionResponse {
                        function_response, ..
                    } => Some(function_response.response.clone()),
                    _ => None,
                })
                .collect();
            let part = match self.asks.get(answers.len()) {
                Some(ask) => Part::FunctionCall {
                    name: "load_skill".into(),
                    args: ask.clone(),
                    id: Some(format!("ask-{}", answers.len())),
                    thought_signature: None,
                },
                None => Part::Text {
                    text: "Done.".into(),
                },
            };
            *self.answers.lock().unwrap() = answers;
            let response = LlmResponse {
                content: Some(Content {
                    role: "model".into(),
                    parts: vec![part],
                }),
                finish_reason: Some(FinishReason::Stop),
                partial: false,
                turn_complete: true,
                ..LlmResponse::default()
            };
            Ok(Box::pin(futures::stream::once(async move { Ok(response) })))
        }
    }

    /// Every installed skill has one file.
    #[derive(Debug)]
    struct OneFile;

    impl sovra_core::skills::SkillResources for OneFile {
        fn read(&self, name: String, path: String) -> sovra_core::skills::SkillResourceFuture {
            Box::pin(async move { Ok(format!("{path} of {name}")) })
        }
    }

    /// What the model gets for `asks` in one turn of a harness with `catalog`, in which
    /// the person picked `picked`.
    fn answers(catalog: &Arc<SkillCatalog>, picked: Option<&str>, asks: Vec<Value>) -> Vec<Value> {
        tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .unwrap()
            .block_on(async {
                let model = Arc::new(AskingModel {
                    asks,
                    answers: Mutex::default(),
                });
                let mut harness = crate::AdkHarness::with_llm_and_tools(
                    &crate::AgentConfig::default(),
                    model.clone(),
                    crate::native_ui::tools(),
                )
                .unwrap()
                .with_skill_library(catalog.clone(), Some(Arc::new(OneFile)))
                .unwrap();
                if let Some(name) = picked {
                    harness = harness.with_skill(catalog.find(name).unwrap()).unwrap();
                }
                let (events, _received) = async_channel::unbounded();
                harness.run_prompt("asking", "Plan dinners", &events).await;
                model.answers.lock().unwrap().clone()
            })
    }

    #[test]
    fn a_skill_the_person_picks_themselves_is_not_found_loaded_or_read_by_the_model() {
        let mut skills = catalog_with_meal_plan().skills().to_vec();
        let own = skills.last_mut().unwrap();
        own.auto_apply = false;
        own.aliases = vec!["dinners".into()];
        let catalog = Arc::new(SkillCatalog::new(skills).unwrap());
        let asks = vec![
            json!({}),
            json!({"query":"meal"}),
            json!({"name":"meal-plan"}),
            json!({"name":"Dinners"}),
            json!({"name":"meal-plan","resource":"menu.md"}),
            json!({"query":"table"}),
            json!({"name":"table"}),
        ];
        let got = answers(&catalog, None, asks.clone());
        assert_eq!(got.len(), asks.len(), "{got:?}");
        for (ask, answer) in asks.iter().zip(&got).take(2) {
            assert!(!answer.to_string().contains("meal-plan"), "{ask}: {answer}");
        }
        for (ask, answer) in asks.iter().zip(&got).skip(2).take(3) {
            let error = answer["error"].as_str().expect("refused");
            // The reply can still tell the person how to start it.
            assert!(error.contains("/meal-plan"), "{ask}: {error}");
            assert!(!answer.to_string().contains("allergies"), "{ask}: {answer}");
            assert!(
                !answer.to_string().contains("menu.md of"),
                "{ask}: {answer}"
            );
        }
        // A built-in that is only left off the standing list is still looked up.
        assert_eq!(got[5]["skills"][0]["name"], "table");
        assert!(
            got[6]["procedure"]
                .as_str()
                .unwrap()
                .contains("render_table")
        );

        // Once picked, the skill works as before, with its own files.
        let got = answers(
            &catalog,
            Some("meal-plan"),
            vec![json!({"name":"meal-plan","resource":"menu.md"})],
        );
        assert_eq!(got[0]["text"], "menu.md of meal-plan");
        // Picking one skill opens no other.
        let got = answers(
            &catalog,
            Some("table"),
            vec![json!({"name":"meal-plan","resource":"menu.md"})],
        );
        assert!(got[0].get("error").is_some());
    }

    fn catalog_with_meal_plan() -> Arc<SkillCatalog> {
        let mut skill = SkillCatalog::default().find("table").unwrap().clone();
        skill.name = "meal-plan".into();
        skill.aliases.clear();
        skill.builtin = false;
        skill.auto_apply = true;
        skill.tools.clear();
        skill.description = "Use when planning the family's meals for the week.".into();
        skill.instructions = "Ask about allergies first, then plan seven dinners.".into();
        let mut skills = sovra_core::skills::builtin_skills();
        skills.push(skill);
        Arc::new(SkillCatalog::new(skills).unwrap())
    }

    #[test]
    fn the_model_applies_a_matching_skill_unasked_and_untrusted_turns_never_see_the_list() {
        tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .unwrap()
            .block_on(async {
                let model = Arc::new(ChoosingModel::default());
                let base = crate::AdkHarness::with_llm_and_tools(
                    &crate::AgentConfig::default(),
                    model.clone(),
                    crate::native_ui::tools(),
                )
                .unwrap();
                let harness = base.with_skill_catalog(catalog_with_meal_plan()).unwrap();
                let (events, _received) = async_channel::unbounded();
                harness
                    .run_prompt("auto-skill", "Plan dinners for next week", &events)
                    .await;
                let procedure = model.procedure.lock().unwrap().clone().expect("loaded");
                assert!(procedure.contains("allergies first"));
                assert!(!procedure.contains("Active user-selected skill."));
                let first = model.prompts.lock().unwrap()[0].clone();
                assert!(first.contains("If nothing clearly matches"));
                // The list names procedures but never discloses their bodies.
                assert!(!first.contains("allergies first"));
                // Rendering tools describe themselves, so their skills stay off the list.
                assert!(!first.contains("\\\"name\\\":\\\"table\\\""));

                model.prompts.lock().unwrap().clear();
                let scoped = harness.for_untrusted_sender().unwrap();
                scoped.run_prompt("stranger", "Plan dinners", &events).await;
                let prompts = model.prompts.lock().unwrap();
                assert!(!prompts.iter().any(|seen| seen.contains("meal-plan")));
            });
    }

    #[test]
    fn discovery_uses_real_capabilities_and_discloses_bodies_only_on_activation() {
        let tools = crate::native_ui::tools();
        let loader = LoadSkill::new(
            Arc::new(SkillCatalog::default()),
            tools.iter().map(|tool| tool.name().into()).collect(),
        );
        let listed = loader.response(&json!({})).to_string();
        assert!(listed.contains("table"));
        assert!(!listed.contains("web-search"));
        assert!(!listed.contains("instructions"));
        let loaded = loader.response(&json!({"name":"table"}));
        assert!(
            loaded["procedure"]
                .as_str()
                .unwrap()
                .contains("render_table")
        );
        assert!(
            loader
                .response(&json!({"name":"files"}))
                .get("error")
                .is_some()
        );
        assert!(
            loader
                .response(&json!({"name":"web-search"}))
                .get("error")
                .is_some()
        );
        assert!(loader.response(&json!({"name":42})).get("error").is_some());
        assert!(
            loader
                .response(&json!({"offset":-1}))
                .get("error")
                .is_some()
        );
        assert!(loader.response(&json!({"query":42})).get("error").is_some());
        assert!(loader.response(&json!([])).get("error").is_some());
        assert_eq!(loader.response(&json!({"offset":100}))["skills"], json!([]));
        assert_eq!(
            loader.response(&json!({"query":"table"}))["skills"][0]["name"],
            "table"
        );
    }
}

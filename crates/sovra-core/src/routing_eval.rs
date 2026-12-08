//! Pure evaluation engine, heuristic complexity scorer, and `rc1-...` route code encoder
//! for [`crate::routing_tree::TreeSpec`].

use std::collections::BTreeMap;

use crate::models::ModelKey;
use crate::providers::{ModelTier, TierLadderEntry};
use crate::routing_tree::{
    BranchOp, DecisionBackend, RouteEvaluation, RoutingConfig, SelectionMode, TraceStep,
    TreeBranch, TreeNode, TreeNodeKind, TypedAnswer,
};
use crate::specialists::{SpecialistAgentSpec, specialist_id_for_route_key};
use crate::web_search::{WEB_SEARCH_AGENT_ID, is_explicit_web_search};

const CODE_UNCERTAIN: u8 = 1;
const CODE_DEFAULT: u8 = 2;
const CODE_BRANCH0: u8 = 3;

/// The words of a lowercased prompt. Signals are matched against whole words, so
/// "current" is not "rent" and "improve" is not "prove".
fn tokens(lower: &str) -> Vec<&str> {
    lower
        .split(|c: char| !(c.is_alphanumeric() || c == '\''))
        .filter(|word| !word.is_empty())
        .collect()
}

/// True when a word, or its plain plural, is in `list`.
fn has_word(tokens: &[&str], list: &[&str]) -> bool {
    tokens.iter().any(|word| {
        list.contains(word) || word.strip_suffix('s').is_some_and(|w| list.contains(&w))
    })
}

/// True when the words of `phrase` appear next to each other, in order.
fn has_words_in_a_row(tokens: &[&str], phrase: &[&str]) -> bool {
    tokens.windows(phrase.len()).any(|window| window == phrase)
}

/// How long the prompt is in words, counting writing without spaces fairly.
fn prompt_words(trimmed: &str) -> usize {
    trimmed
        .split_whitespace()
        .count()
        .max(crate::ai_tiers::unspaced_words(trimmed))
}

/// Words that only programmers use.
const CODE_WORDS: &[&str] = &[
    "fn",
    "def",
    "impl",
    "refactor",
    "refactoring",
    "debug",
    "debugging",
    "coding",
    "codebase",
    "programming",
];

/// Everyday words that mean programming only beside another programming word.
const CODE_HINTS: &[&str] = &["rust", "class", "trait", "compile", "compiler"];

/// Programming words that turn a hint into a signal.
const CODE_CONTEXT: &[&str] = &[
    "function",
    "bug",
    "script",
    "python",
    "javascript",
    "typescript",
    "java",
    "sql",
    "api",
    "snippet",
    "async",
    "struct",
    "enum",
    "crate",
    "method",
    "variable",
    "implement",
    "implementation",
    "repo",
    "repository",
    "syntax",
    "program",
    "error",
];

/// Words before "code" that make it something other than program code ("post code").
const NOT_PROGRAM_CODE: &[&str] = &[
    "post",
    "zip",
    "dress",
    "area",
    "discount",
    "promo",
    "voucher",
    "coupon",
    "qr",
    "bar",
    "country",
    "dialling",
    "dialing",
    "access",
    "security",
    "verification",
    "pin",
    "sort",
    "tax",
    "morse",
    "link",
];

fn mentions_code(lower: &str, tokens: &[&str]) -> bool {
    if lower.contains("```") || has_word(tokens, CODE_WORDS) {
        return true;
    }
    let program_code = tokens.iter().enumerate().any(|(at, word)| {
        matches!(*word, "code" | "codes")
            && !at
                .checked_sub(1)
                .is_some_and(|before| NOT_PROGRAM_CODE.contains(&tokens[before]))
            && !has_words_in_a_row(&tokens[at..], &[word, "of", "conduct"])
    });
    if program_code {
        return true;
    }
    let hints = CODE_HINTS
        .iter()
        .filter(|hint| has_word(tokens, &[**hint]))
        .count();
    hints >= 2 || (hints == 1 && has_word(tokens, CODE_CONTEXT))
}

/// "stock" as in shares, not "in stock", "out of stock", "stock up" or "chicken stock".
fn mentions_stocks(tokens: &[&str]) -> bool {
    tokens.iter().enumerate().any(|(at, word)| match *word {
        "stocks" => true,
        "stock" => {
            let before = at.checked_sub(1).map(|before| tokens[before]);
            let after = tokens.get(at + 1).copied();
            !matches!(
                before,
                Some("in" | "of" | "chicken" | "vegetable" | "beef" | "fish")
            ) && after != Some("up")
        }
        _ => false,
    })
}

/// Computes `CogniRouteSLM`'s zero-dependency heuristic difficulty tier and synthetic
/// `SovraSRX` decision answers for offline / fallback / floor evaluation.
pub fn heuristic_answers(prompt: &str) -> (ModelTier, BTreeMap<String, TypedAnswer>) {
    let trimmed = prompt.trim();
    let lower = trimmed.to_lowercase();
    let tokens = tokens(&lower);
    let word_count = prompt_words(trimmed);
    let word = |list: &[&str]| has_word(&tokens, list);
    let in_a_row = |phrase: &[&str]| has_words_in_a_row(&tokens, phrase);

    let has_code = mentions_code(&lower, &tokens);
    let has_math = word(&["prove", "theorem", "integral", "equation", "matrix"]);
    let has_market = mentions_stocks(&tokens)
        || word(&["ticker", "nasdaq", "earnings"])
        || in_a_row(&["share", "price"]);
    let has_housing = word(&[
        "rent",
        "renting",
        "rental",
        "apartment",
        "villa",
        "mortgage",
        "property",
    ]);
    let has_search = word(&["latest", "news", "search", "today", "weather"]);
    let has_multi_step = word_count > 45
        || word(&["compare", "architecture"])
        || in_a_row(&["step", "by", "step"])
        || in_a_row(&["design", "a"])
        || in_a_row(&["and", "then"]);
    let explicit_web = is_explicit_web_search(&lower);
    let is_greeting = is_short_greeting(&tokens, word_count) && !explicit_web;

    let tier = if explicit_web {
        ModelTier::Fast
    } else if has_code || has_math || has_multi_step {
        ModelTier::Deep
    } else if has_market || has_housing || has_search || word_count > 16 {
        ModelTier::Standard
    } else {
        ModelTier::Fast
    };

    let (route_choice, route_conf_bp) = if explicit_web {
        // Topic words inside the query must not push this onto the planner.
        ("single_task", 970)
    } else if is_greeting && !has_search && !has_code {
        ("chat_reply", 930)
    } else if has_multi_step {
        ("multi_step", 910)
    } else {
        ("single_task", 880)
    };

    let live_bp = if explicit_web || has_search || has_market || has_housing {
        920
    } else {
        80
    };

    let (spec_choice, spec_conf_bp) = if explicit_web {
        ("web_search", 980)
    } else if has_code {
        ("coding", 920)
    } else if has_market {
        ("stock_market", 900)
    } else if has_housing {
        ("housing_market", 890)
    } else if has_search {
        ("web_search", 880)
    } else {
        ("general", 750)
    };

    let mut map = BTreeMap::new();
    map.insert(
        "route".to_owned(),
        TypedAnswer {
            choice: Some(route_choice.to_owned()),
            confidence_bp: route_conf_bp,
            noul_bp: None,
            tier: None,
        },
    );
    map.insert(
        "needs_live_data".to_owned(),
        TypedAnswer {
            choice: None,
            confidence_bp: 900,
            noul_bp: Some(live_bp),
            tier: None,
        },
    );
    map.insert(
        "specialist".to_owned(),
        TypedAnswer {
            choice: Some(spec_choice.to_owned()),
            confidence_bp: spec_conf_bp,
            noul_bp: None,
            tier: None,
        },
    );
    (tier, map)
}

/// Evaluates the active [`RoutingConfig`] and specialist roster for `prompt`, returning
/// the resolved model, specialist agent, route code, and full decision trace.
pub fn evaluate_routing(
    config: &RoutingConfig,
    specialists: &[SpecialistAgentSpec],
    prompt: &str,
    external_answers: Option<&BTreeMap<String, TypedAnswer>>,
    backend_used: DecisionBackend,
) -> RouteEvaluation {
    let fallback_model = config
        .global_model
        .clone()
        .unwrap_or_else(|| resolve_tier_model(&config.tier_ladder, ModelTier::Standard));

    let evaluation = match config.mode {
        SelectionMode::SingleGlobalModel => RouteEvaluation {
            route_kind: "single_global".to_owned(),
            tier: ModelTier::Standard,
            specialist_id: Some("OrchestratorAgent".to_owned()),
            selected_model: fallback_model.clone(),
            confidence_bp: 1000,
            route_code: "rc1-global-00".to_owned(),
            reason: format!("Pinned global model: {}", fallback_model.model_id),
            backend_used: DecisionBackend::EmbeddedHeuristic,
            trace: vec![TraceStep {
                node_id: "global".to_owned(),
                node_label: "Single Global Model".to_owned(),
                summary: format!("Pinned to {}", fallback_model.model_id),
                next_node: None,
            }],
        },
        SelectionMode::PerAgentModel => {
            let (heur_tier, heur_map) = heuristic_answers(prompt);
            let spec_key = heur_map
                .get("specialist")
                .and_then(|a| a.choice.as_deref())
                .unwrap_or("general");
            let spec_id =
                specialist_id_for_route_key(specialists, spec_key).unwrap_or("OrchestratorAgent");
            let agent = specialists.iter().find(|a| a.id == spec_id);
            let tier = agent.map_or(heur_tier, |a| a.preferred_tier);
            let model = agent
                .and_then(|a| a.model_override.clone())
                .or_else(|| config.global_model.clone())
                .unwrap_or_else(|| resolve_tier_model(&config.tier_ladder, tier));
            RouteEvaluation {
                route_kind: "per_agent".to_owned(),
                tier,
                specialist_id: Some(spec_id.to_owned()),
                selected_model: model.clone(),
                confidence_bp: 950,
                route_code: format!("rc1-agent-{spec_key}"),
                reason: format!("Agent {spec_id} -> {}", model.model_id),
                backend_used: DecisionBackend::EmbeddedHeuristic,
                trace: vec![TraceStep {
                    node_id: spec_id.to_owned(),
                    node_label: format!("Specialist: {spec_id}"),
                    summary: format!(
                        "Configured model {} ({})",
                        model.model_id,
                        tier.short_label()
                    ),
                    next_node: None,
                }],
            }
        }
        SelectionMode::DynamicTreeRouting => {
            evaluate_tree_spec(config, specialists, prompt, external_answers, backend_used)
        }
    };
    settle_web_search(config, specialists, prompt, evaluation)
}

/// A short message that opens with a greeting word, not merely with its letters:
/// "History of Rome?" starts with "hi" and is not a greeting.
fn is_short_greeting(tokens: &[&str], word_count: usize) -> bool {
    word_count <= 12
        && matches!(
            tokens,
            ["hi" | "hello" | "hey" | "thanks", ..] | ["thank", "you", ..] | ["what", "time", ..]
        )
}

/// An explicit "search the web" phrase selects `WebSearchAgent` even when an
/// external decision model, or a topic keyword such as "rust", disagrees.
/// A short greeting is never that specialist.
fn settle_web_search(
    config: &RoutingConfig,
    specialists: &[SpecialistAgentSpec],
    prompt: &str,
    mut evaluation: RouteEvaluation,
) -> RouteEvaluation {
    if config.mode == SelectionMode::SingleGlobalModel {
        return evaluation;
    }
    if is_explicit_web_search(prompt) {
        if evaluation.specialist_id.as_deref() == Some(WEB_SEARCH_AGENT_ID) {
            return evaluation;
        }
        let agent = specialists
            .iter()
            .find(|agent| agent.id == WEB_SEARCH_AGENT_ID);
        let tier = ModelTier::Fast;
        let model = agent
            .and_then(|agent| agent.model_override.clone())
            .or_else(|| config.global_model.clone())
            .unwrap_or_else(|| resolve_tier_model(&config.tier_ladder, tier));
        "direct_dispatch".clone_into(&mut evaluation.route_kind);
        evaluation.tier = tier;
        evaluation.specialist_id = Some(WEB_SEARCH_AGENT_ID.to_owned());
        evaluation.selected_model = model;
        evaluation.confidence_bp = evaluation.confidence_bp.max(960);
        evaluation.reason = format!(
            "Explicit web search -> {WEB_SEARCH_AGENT_ID} ({})",
            tier.short_label()
        );
        evaluation.trace.push(TraceStep {
            node_id: "leaf_web_search".to_owned(),
            node_label: "Direct Dispatch · WebSearchAgent".to_owned(),
            summary: "Explicit web-search phrasing overrides topic keywords".to_owned(),
            next_node: None,
        });
        return evaluation;
    }
    let trimmed = prompt.trim();
    let lower = trimmed.to_lowercase();
    if is_short_greeting(&tokens(&lower), prompt_words(trimmed))
        && evaluation.specialist_id.as_deref() == Some(WEB_SEARCH_AGENT_ID)
    {
        evaluation.specialist_id = None;
        "fast_reply".clone_into(&mut evaluation.route_kind);
        evaluation.tier = ModelTier::Fast;
        "Greeting stays on the fast reply path".clone_into(&mut evaluation.reason);
    }
    evaluation
}

fn evaluate_tree_spec(
    config: &RoutingConfig,
    specialists: &[SpecialistAgentSpec],
    prompt: &str,
    external_answers: Option<&BTreeMap<String, TypedAnswer>>,
    backend_used: DecisionBackend,
) -> RouteEvaluation {
    let (heur_tier, heur_answers) = heuristic_answers(prompt);
    let answers = external_answers.unwrap_or(&heur_answers);
    let mut trace = Vec::new();
    let mut codes = Vec::new();
    let mut current_id = Some(config.tree.root.clone());
    let mut final_conf_bp = 900u32;

    for _ in 0..16 {
        let Some(ref cid) = current_id else { break };
        let Some(node) = config.tree.nodes.iter().find(|n| &n.id == cid) else {
            break;
        };
        if let TreeNodeKind::Route { target } = &node.kind {
            let mut effective_tier = target.tier;
            if config.tree.heuristic_floor
                && heur_tier > effective_tier
                && target.specialist_id.is_none()
            {
                effective_tier = heur_tier;
            }
            let specialist_override = target
                .specialist_id
                .as_deref()
                .and_then(|id| specialists.iter().find(|s| s.id == id))
                .and_then(|s| s.model_override.clone());
            // A route's preferred model belongs to the route's own tier. When the
            // floor raised the tier, the ladder's model for the raised tier answers,
            // so the tier shown is the tier used.
            let floor_raised = effective_tier != target.tier;
            let preferred = (!floor_raised)
                .then(|| target.preferred_models.first().cloned())
                .flatten();
            let selected_model = specialist_override
                .or(preferred)
                .unwrap_or_else(|| resolve_tier_model(&config.tier_ladder, effective_tier));

            trace.push(TraceStep {
                node_id: node.id.clone(),
                node_label: node.label.clone(),
                summary: format!(
                    "Route={} · {} · Model={}",
                    target.route_kind,
                    effective_tier.label(),
                    selected_model.model_id
                ),
                next_node: None,
            });
            let route_code = encode_route_code(&config.tree.id, config.tree.version, &codes);
            return RouteEvaluation {
                route_kind: target.route_kind.clone(),
                tier: effective_tier,
                specialist_id: target.specialist_id.clone(),
                selected_model,
                confidence_bp: final_conf_bp,
                route_code,
                reason: format!(
                    "{} via {} ({})",
                    node.label,
                    backend_used.default_model_id(),
                    effective_tier.short_label()
                ),
                backend_used,
                trace,
            };
        }

        let (step, code, next) = step_non_leaf_node(node, prompt, heur_tier, answers);
        if let Some(ans) = answers.get(&node.id) {
            final_conf_bp = final_conf_bp.min(ans.confidence_bp);
        }
        trace.push(step);
        codes.push(code);
        current_id = next;
    }

    let fallback_model = resolve_tier_model(&config.tier_ladder, ModelTier::Deep);
    RouteEvaluation {
        route_kind: "full_plan".to_owned(),
        tier: ModelTier::Deep,
        specialist_id: Some("OrchestratorAgent".to_owned()),
        selected_model: fallback_model,
        confidence_bp: 500,
        route_code: encode_route_code(&config.tree.id, config.tree.version, &codes),
        reason: "fail-open -> full_plan".to_owned(),
        backend_used,
        trace,
    }
}

fn step_non_leaf_node(
    node: &TreeNode,
    prompt: &str,
    heur_tier: ModelTier,
    answers: &BTreeMap<String, TypedAnswer>,
) -> (TraceStep, u8, Option<String>) {
    match &node.kind {
        TreeNodeKind::Rule { field } => {
            let num_val = match field.as_str() {
                "prompt_chars" => u32::try_from(prompt.chars().count()).unwrap_or(u32::MAX),
                _ => 0,
            };
            match_branches(
                node,
                &num_val.to_string(),
                Some(num_val),
                &format!("{field}={num_val}"),
            )
        }
        TreeNodeKind::Difficulty => {
            let t_str = heur_tier.as_u8().to_string();
            match_branches(
                node,
                &t_str,
                Some(u32::from(heur_tier.as_u8())),
                &format!("difficulty={}", heur_tier.label()),
            )
        }
        TreeNodeKind::Decision {
            min_confidence_pct,
            uncertain_next,
            ..
        } => {
            let ans = answers.get(&node.id).cloned().unwrap_or_default();
            let req_bp = u32::from(*min_confidence_pct) * 10;
            if ans.confidence_bp < req_bp && uncertain_next.is_some() {
                let next = uncertain_next.clone();
                let step = TraceStep {
                    node_id: node.id.clone(),
                    node_label: node.label.clone(),
                    summary: format!(
                        "low confidence ({}.{}% < {}%) -> uncertain",
                        ans.confidence_bp / 10,
                        ans.confidence_bp % 10,
                        min_confidence_pct
                    ),
                    next_node: next.clone(),
                };
                return (step, CODE_UNCERTAIN, next);
            }
            let str_val = ans.choice.clone().unwrap_or_default();
            let num_val = ans.noul_bp;
            let detail = if let Some(p) = num_val {
                format!("p_yes={}", probability(p))
            } else {
                format!("choice={str_val} (p={})", probability(ans.confidence_bp))
            };
            match_branches(node, &str_val, num_val, &detail)
        }
        TreeNodeKind::Route { .. } => unreachable!(),
    }
}

/// Thousandths written as a probability: 80 is `0.080`, 1000 is `1.000`.
fn probability(thousandths: u32) -> String {
    let p = thousandths.min(1000);
    format!("{}.{:03}", p / 1000, p % 1000)
}

fn match_branches(
    node: &TreeNode,
    str_val: &str,
    num_val: Option<u32>,
    detail: &str,
) -> (TraceStep, u8, Option<String>) {
    for (idx, branch) in node.branches.iter().enumerate() {
        if branch_matches(branch, str_val, num_val) {
            let next = Some(branch.next.clone());
            let code = CODE_BRANCH0.saturating_add(u8::try_from(idx).unwrap_or(0));
            return (
                TraceStep {
                    node_id: node.id.clone(),
                    node_label: node.label.clone(),
                    summary: format!("{detail} -> matched '{}'", branch.label),
                    next_node: next.clone(),
                },
                code,
                next,
            );
        }
    }
    (
        TraceStep {
            node_id: node.id.clone(),
            node_label: node.label.clone(),
            summary: format!("{detail} -> default edge"),
            next_node: node.default_next.clone(),
        },
        CODE_DEFAULT,
        node.default_next.clone(),
    )
}

fn branch_matches(branch: &TreeBranch, str_val: &str, num_val: Option<u32>) -> bool {
    match &branch.op {
        BranchOp::Always => true,
        BranchOp::Eq(expected) => str_val.eq_ignore_ascii_case(expected),
        BranchOp::In(options) => options.iter().any(|o| o.eq_ignore_ascii_case(str_val)),
        BranchOp::GteMillis(threshold) => num_val.is_some_and(|v| v >= *threshold),
        BranchOp::LteMillis(threshold) => num_val.is_some_and(|v| v <= *threshold),
        BranchOp::IsTrue => str_val == "true" || num_val.is_some_and(|v| v >= 500),
        BranchOp::IsFalse => str_val == "false" || num_val.is_some_and(|v| v < 500),
    }
}

pub fn resolve_tier_model(ladder: &[TierLadderEntry], tier: ModelTier) -> ModelKey {
    ladder
        .iter()
        .find(|e| e.tier == tier)
        .or_else(|| ladder.first())
        .map_or_else(
            || ModelKey {
                connection_id: "openrouter".to_owned(),
                model_id: "google/gemini-2.5-flash".to_owned(),
            },
            |e| e.key.clone(),
        )
}

fn encode_route_code(tree_id: &str, version: u32, codes: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut hex_path = String::with_capacity(codes.len() * 2);
    for b in codes {
        let _ = write!(hex_path, "{b:02x}");
    }
    let short_id: String = tree_id
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .take(6)
        .collect();
    format!(
        "rc1-{short_id}v{version}-{}",
        if hex_path.is_empty() { "00" } else { &hex_path }
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::specialists::default_sovra_srx_agents;

    #[test]
    fn routes_greeting_to_fast_reply_tier_0() {
        let cfg = RoutingConfig::default();
        let agents = default_sovra_srx_agents();
        let eval = evaluate_routing(
            &cfg,
            &agents,
            "Hi there, thank you!",
            None,
            DecisionBackend::Laya,
        );
        assert_eq!(eval.route_kind, "fast_reply");
        assert_eq!(eval.tier, ModelTier::Fast);
        assert!(eval.route_code.starts_with("rc1-"));
    }

    #[test]
    fn routes_coding_task_to_coding_agent_and_deep_tier() {
        let cfg = RoutingConfig::default();
        let agents = default_sovra_srx_agents();
        let eval = evaluate_routing(
            &cfg,
            &agents,
            "Please debug and refactor this Rust impl block",
            None,
            DecisionBackend::OpenJev,
        );
        assert_eq!(eval.route_kind, "direct_dispatch");
        assert_eq!(eval.specialist_id.as_deref(), Some("CodingAgent"));
        assert_eq!(eval.tier, ModelTier::Deep);
    }

    #[test]
    fn per_agent_mode_honors_individual_specialist_override() {
        let mut cfg = RoutingConfig {
            mode: SelectionMode::PerAgentModel,
            ..RoutingConfig::default()
        };
        let mut agents = default_sovra_srx_agents();
        let custom_key = ModelKey {
            connection_id: "ollama".to_owned(),
            model_id: "qwen3-coder:32b".to_owned(),
        };
        agents
            .iter_mut()
            .find(|a| a.id == "CodingAgent")
            .unwrap()
            .model_override = Some(custom_key.clone());

        let eval = evaluate_routing(
            &cfg,
            &agents,
            "Write a Rust trait implementation",
            None,
            DecisionBackend::EmbeddedHeuristic,
        );
        assert_eq!(eval.selected_model, custom_key);

        cfg.mode = SelectionMode::SingleGlobalModel;
        let global_key = ModelKey {
            connection_id: "openrouter".to_owned(),
            model_id: "openai/gpt-5.6-sol".to_owned(),
        };
        cfg.global_model = Some(global_key.clone());
        let global_eval = evaluate_routing(
            &cfg,
            &agents,
            "Write a Rust trait implementation",
            None,
            DecisionBackend::EmbeddedHeuristic,
        );
        assert_eq!(global_eval.selected_model, global_key);
    }

    #[test]
    fn explicit_web_search_beats_topic_keywords() {
        let cfg = RoutingConfig::default();
        let agents = default_sovra_srx_agents();
        let eval = evaluate_routing(
            &cfg,
            &agents,
            "search the web for rust async traits",
            None,
            DecisionBackend::EmbeddedHeuristic,
        );
        assert_eq!(eval.specialist_id.as_deref(), Some("WebSearchAgent"));
        assert_eq!(eval.route_kind, "direct_dispatch");

        let hello = evaluate_routing(
            &cfg,
            &agents,
            "hello",
            None,
            DecisionBackend::EmbeddedHeuristic,
        );
        assert_ne!(hello.specialist_id.as_deref(), Some("WebSearchAgent"));
    }

    #[test]
    fn explicit_web_search_overrides_an_external_coding_answer() {
        let cfg = RoutingConfig::default();
        let agents = default_sovra_srx_agents();
        let mut external = BTreeMap::new();
        external.insert(
            "route".to_owned(),
            TypedAnswer {
                choice: Some("single_task".to_owned()),
                confidence_bp: 990,
                noul_bp: None,
                tier: None,
            },
        );
        external.insert(
            "specialist".to_owned(),
            TypedAnswer {
                choice: Some("coding".to_owned()),
                confidence_bp: 990,
                noul_bp: None,
                tier: None,
            },
        );
        let eval = evaluate_routing(
            &cfg,
            &agents,
            "search the web for rust release notes",
            Some(&external),
            DecisionBackend::Laya,
        );
        assert_eq!(eval.specialist_id.as_deref(), Some("WebSearchAgent"));
    }

    fn route(prompt: &str) -> RouteEvaluation {
        evaluate_routing(
            &RoutingConfig::default(),
            &default_sovra_srx_agents(),
            prompt,
            None,
            DecisionBackend::EmbeddedHeuristic,
        )
    }

    /// Regression: signals were matched as fragments, so "current" was housing
    /// ("rent"), "trust" was code ("rust") and "History" was a greeting ("hi").
    #[test]
    fn ordinary_words_do_not_select_a_specialist_or_the_complex_tier() {
        for prompt in [
            "What is the current temperature of the sun?",
            "Why are my parents so different?",
            "Can I trust this email?",
            "I'm frustrated with my boss",
            "what's my postcode",
            "What is the post code for Leeds?",
            "my class starts at 9",
            "How do I improve my CV?",
            "Did they approve it?",
            "Is there a hotel in Stockholm?",
            "is it in stock",
            "Help me with my research paper outline",
        ] {
            let (tier, answers) = heuristic_answers(prompt);
            assert_eq!(
                answers["specialist"].choice.as_deref(),
                Some("general"),
                "{prompt}"
            );
            assert_ne!(tier, ModelTier::Deep, "{prompt}");
            assert_eq!(answers["needs_live_data"].noul_bp, Some(80), "{prompt}");
            let eval = route(prompt);
            assert_ne!(eval.tier, ModelTier::Deep, "{prompt}");
            assert!(
                !matches!(
                    eval.specialist_id.as_deref(),
                    Some("CodingAgent" | "StockMarketAgent" | "HousingMarketAgent")
                ),
                "{prompt}: {:?}",
                eval.specialist_id
            );
        }
    }

    #[test]
    fn a_word_that_starts_with_hi_is_not_a_greeting() {
        for prompt in [
            "History of the Roman empire?",
            "Hire or promote?",
            "High blood pressure diet",
        ] {
            let (_, answers) = heuristic_answers(prompt);
            assert_ne!(
                answers["route"].choice.as_deref(),
                Some("chat_reply"),
                "{prompt}"
            );
        }
        for prompt in ["hi", "Hey, how's it going", "Thank you so much!", "thanks"] {
            let (_, answers) = heuristic_answers(prompt);
            assert_eq!(
                answers["route"].choice.as_deref(),
                Some("chat_reply"),
                "{prompt}"
            );
        }
    }

    #[test]
    fn whole_word_signals_still_select_their_specialist() {
        for (prompt, specialist) in [
            ("Write code to sort a list", "coding"),
            ("Why won't this Rust trait compile?", "coding"),
            ("fix the bug in my class", "coding"),
            ("How are tech stocks doing", "stock_market"),
            ("What is the Apple share price", "stock_market"),
            (
                "Should I rent or buy an apartment in Leeds",
                "housing_market",
            ),
            ("Any news about the storm", "web_search"),
        ] {
            let (_, answers) = heuristic_answers(prompt);
            assert_eq!(
                answers["specialist"].choice.as_deref(),
                Some(specialist),
                "{prompt}"
            );
        }
        assert_eq!(heuristic_answers("Prove the theorem").0, ModelTier::Deep);
    }

    #[test]
    fn long_requests_without_spaces_are_not_the_simple_tier() {
        let chinese = "请为一个在线书店设计数据库结构包括用户订单库存和评论".repeat(16);
        assert_ne!(heuristic_answers(&chinese).0, ModelTier::Fast);
        assert_eq!(heuristic_answers("你好").0, ModelTier::Fast);
    }

    #[test]
    fn housing_questions_reach_the_housing_helper_and_its_chosen_ai() {
        let cfg = RoutingConfig::default();
        let mut agents = default_sovra_srx_agents();
        let chosen = ModelKey {
            connection_id: "ollama".to_owned(),
            model_id: "housing-model".to_owned(),
        };
        agents
            .iter_mut()
            .find(|agent| agent.id == "HousingMarketAgent")
            .expect("the housing helper ships")
            .model_override = Some(chosen.clone());
        let prompt = "Is it better to rent or buy an apartment in Leeds?";
        let eval = evaluate_routing(
            &cfg,
            &agents,
            prompt,
            None,
            DecisionBackend::EmbeddedHeuristic,
        );
        assert_eq!(eval.specialist_id.as_deref(), Some("HousingMarketAgent"));
        assert_eq!(eval.selected_model, chosen);
        let stocks = evaluate_routing(
            &cfg,
            &agents,
            "How are tech stocks doing",
            None,
            DecisionBackend::EmbeddedHeuristic,
        );
        assert_eq!(stocks.specialist_id.as_deref(), Some("StockMarketAgent"));
        assert_ne!(stocks.selected_model, chosen);
        // A changed tree must not share route codes with the one before it.
        assert_ne!(eval.route_code, stocks.route_code);
        assert!(eval.route_code.contains("v2-"), "{}", eval.route_code);
    }

    #[test]
    fn a_tier_raised_by_the_floor_uses_that_tiers_ai_not_the_routes_preferred_one() {
        let mut cfg = RoutingConfig::default();
        let cheap = ModelKey {
            connection_id: "openrouter".to_owned(),
            model_id: "cheap/fast".to_owned(),
        };
        let mut pinned = 0;
        for node in &mut cfg.tree.nodes {
            if let TreeNodeKind::Route { target } = &mut node.kind
                && target.specialist_id.is_none()
                && target.tier == ModelTier::Fast
            {
                target.preferred_models = vec![cheap.clone()];
                pinned += 1;
            }
        }
        assert!(
            pinned > 0,
            "the default tree has a fast leaf without a helper"
        );
        let agents = default_sovra_srx_agents();
        let mut answers = BTreeMap::new();
        for (node, choice) in [("route", "chat_reply"), ("specialist", "general")] {
            answers.insert(
                node.to_owned(),
                TypedAnswer {
                    choice: Some(choice.to_owned()),
                    confidence_bp: 990,
                    noul_bp: None,
                    tier: None,
                },
            );
        }
        // An easy message keeps the route's preferred AI.
        let easy = evaluate_routing(
            &cfg,
            &agents,
            "hello",
            Some(&answers),
            DecisionBackend::Laya,
        );
        assert_eq!(easy.tier, ModelTier::Fast);
        assert_eq!(easy.selected_model, cheap);
        // A hard one is raised, and the AI follows the tier that is reported.
        let hard = evaluate_routing(
            &cfg,
            &agents,
            "```rust\nfn main() {}\n```",
            Some(&answers),
            DecisionBackend::Laya,
        );
        assert_eq!(hard.tier, ModelTier::Deep);
        assert_eq!(
            hard.selected_model,
            resolve_tier_model(&cfg.tier_ladder, ModelTier::Deep)
        );
        assert_ne!(hard.selected_model, cheap);
    }

    #[test]
    fn probabilities_in_the_trace_read_as_probabilities() {
        assert_eq!(probability(0), "0.000");
        assert_eq!(probability(80), "0.080");
        assert_eq!(probability(95), "0.095");
        assert_eq!(probability(999), "0.999");
        assert_eq!(probability(1000), "1.000");
        assert_eq!(probability(5000), "1.000");
    }
}

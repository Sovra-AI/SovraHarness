use super::*;

fn draft(
    id: &str,
    run: &str,
    at_ms: u64,
    activity: &str,
    consent: ConsentScope,
) -> ObservationDraft {
    ObservationDraft {
        id: id.into(),
        run_id: run.into(),
        at_ms,
        activity: activity.into(),
        actor: ActorKind::Agent,
        plugin_id: None,
        model_id: Some("model-a".into()),
        tool_id: Some(activity.into()),
        duration_ms: Some(12),
        token_usage: Some(TokenUse {
            input: 3,
            output: 4,
        }),
        outcome: Outcome::Success,
        consent,
        source_refs: vec![SourceRef {
            id: format!("source-{run}"),
            revision: 1,
        }],
        reasoning: None,
    }
}

fn plugin_draft(
    id: &str,
    run: &str,
    at_ms: u64,
    activity: &str,
    plugin_id: &str,
    kind: PluginKind,
    outcome: Outcome,
) -> ObservationDraft {
    ObservationDraft {
        plugin_id: Some(plugin_id.into()),
        actor: ActorKind::Plugin(kind),
        outcome,
        source_refs: vec![SourceRef {
            id: format!("plugin-source-{plugin_id}"),
            revision: 1,
        }],
        ..draft(id, run, at_ms, activity, ConsentScope::Local)
    }
}

fn record_all(log: &mut MiningLog, drafts: Vec<ObservationDraft>) {
    for draft in drafts {
        log.record(draft).expect("observation");
    }
}

#[test]
fn association_measures_are_exact_and_skip_consent_and_rare_itemsets() {
    let mut log = MiningLog::default();
    let mut drafts = Vec::new();
    for (index, run) in ["r1", "r2", "r3"].iter().enumerate() {
        let at = index as u64 * 10;
        drafts.push(draft(
            &format!("{run}-research"),
            run,
            at,
            "research",
            ConsentScope::Local,
        ));
        drafts.push(draft(
            &format!("{run}-report"),
            run,
            at + 1,
            "report",
            ConsentScope::Local,
        ));
    }
    drafts.push(draft(
        "r4-research",
        "r4",
        40,
        "research",
        ConsentScope::Local,
    ));
    drafts.push(draft("r5-note", "r5", 50, "note", ConsentScope::Local));
    // Same pair, outside consent: it must not change support, confidence or lift.
    drafts.push(draft(
        "r6-research",
        "r6",
        60,
        "research",
        ConsentScope::Excluded,
    ));
    drafts.push(draft(
        "r6-report",
        "r6",
        61,
        "report",
        ConsentScope::Excluded,
    ));
    // An excluded activity inside an included run is not an item.
    drafts.push(draft(
        "r1-secret",
        "r1",
        2,
        "secret",
        ConsentScope::Excluded,
    ));
    record_all(&mut log, drafts);

    log.discover(1_000, Floor::new(Ratio::new(3, 5), 1), None);
    let rule = log
        .insights()
        .iter()
        .find(|insight| insight.id == "apriori:research=>report")
        .expect("research => report");
    match &rule.body {
        PatternBody::Association {
            antecedent,
            consequent,
            support,
            confidence,
            lift,
        } => {
            assert_eq!(antecedent.as_slice(), ["research"]);
            assert_eq!(consequent, "report");
            assert_eq!(*support, Ratio::new(3, 5));
            assert_eq!(*confidence, Ratio::new(3, 4));
            assert_eq!(*lift, Ratio::new(5, 4));
        }
        _ => panic!("an unordered pair is not a sequence"),
    }
    assert_eq!(rule.algorithm, Algorithm::Apriori);
    assert_eq!(rule.status, InsightStatus::Candidate);
    assert!(rule.observation_ids.iter().any(|id| id == "r1-research"));
    assert!(
        log.insights()
            .iter()
            .all(|insight| !insight.id.contains("note") && !insight.id.contains("secret"))
    );
}

#[test]
fn sequential_patterns_keep_order_and_allow_gaps() {
    let sequences = [
        vec![
            "research".into(),
            "validate".into(),
            "generate".into(),
            "review".into(),
        ],
        vec![
            "research".into(),
            "validate".into(),
            "generate".into(),
            "review".into(),
        ],
        vec!["research".into(), "generate".into(), "review".into()],
    ];
    let floor = Floor::new(Ratio::new(2, 3), 2);
    let first = sequence::mine(&sequences, floor);
    let second = sequence::mine(&sequences, floor);
    assert_eq!(first, second);
    let gapped = first
        .iter()
        .find(|pattern| pattern.steps == ["research", "generate", "review"])
        .expect("gapped subsequence");
    assert_eq!(gapped.support, Ratio::new(1, 1));
    // Contiguous-only mining would see research then generate in one sequence.
    let gap = first
        .iter()
        .find(|pattern| pattern.steps == ["research", "generate"])
        .expect("gap between research and generate");
    assert_eq!(gap.support, Ratio::new(1, 1));
    assert!(
        first
            .iter()
            .all(|pattern| pattern.steps != ["review", "generate", "research"])
    );
}

#[test]
fn a_pair_that_only_co_occurs_is_not_an_ordered_sequence() {
    let mut log = MiningLog::default();
    record_all(
        &mut log,
        vec![
            draft("a-report", "a", 1, "report", ConsentScope::Local),
            draft("a-finance", "a", 2, "finance", ConsentScope::Local),
            draft("b-finance", "b", 1, "finance", ConsentScope::Local),
            draft("b-report", "b", 2, "report", ConsentScope::Local),
        ],
    );
    log.discover(10, Floor::new(Ratio::new(1, 1), 2), None);
    assert!(log.insights().iter().any(|insight| {
        matches!(
            &insight.body,
            PatternBody::Association { support, .. } if *support == Ratio::new(1, 1)
        )
    }));
    assert!(log.insights().iter().all(|insight| {
        !matches!(
            insight.body,
            PatternBody::Sequence { .. } | PatternBody::Flow { .. }
        )
    }));
}

#[test]
fn insights_stay_out_of_memory_and_skills_and_leave_when_consent_or_sources_do() {
    let mut log = MiningLog::default();
    let mut drafts = Vec::new();
    for (index, run) in ["r1", "r2", "r3"].iter().enumerate() {
        let at = index as u64;
        drafts.push(draft(
            &format!("{run}-research"),
            run,
            at,
            "research",
            ConsentScope::Local,
        ));
        drafts.push(draft(
            &format!("{run}-report"),
            run,
            at + 10,
            "report",
            ConsentScope::Local,
        ));
    }
    record_all(&mut log, drafts);
    log.discover(50, Floor::new(Ratio::new(1, 1), 2), Some(80));
    let insight = log
        .insights()
        .iter()
        .find(|insight| insight.id == "apriori:research=>report")
        .expect("candidate")
        .clone();
    assert_eq!(insight.status, InsightStatus::Candidate);
    assert_eq!(log.facts_written(), 0);
    assert_eq!(store_as_fact(&insight), Err(MiningError::NotAFact));
    assert_eq!(approve_as_skill(&insight), Err(MiningError::NotASkill));
    let catalog = crate::skills::SkillCatalog::default();
    assert!(catalog.find(&insight.id).is_none());

    log.withdraw_source("source-r1");
    assert_eq!(
        log.insights()
            .iter()
            .find(|item| item.id == insight.id)
            .map(|item| item.status),
        Some(InsightStatus::Invalid)
    );
    assert!(log.applicable(60).iter().all(|item| item.id != insight.id));

    let mut consented = MiningLog::default();
    record_all(
        &mut consented,
        vec![
            draft("c1", "c", 1, "research", ConsentScope::Local),
            draft("c2", "c", 2, "report", ConsentScope::Local),
            draft("d1", "d", 1, "research", ConsentScope::Local),
            draft("d2", "d", 2, "report", ConsentScope::Local),
        ],
    );
    consented.discover(10, Floor::new(Ratio::new(1, 1), 2), None);
    consented.withdraw_consent("c1");
    assert_eq!(
        consented
            .insights()
            .iter()
            .find(|item| item.id == "apriori:research=>report")
            .map(|item| item.status),
        Some(InsightStatus::Withdrawn)
    );
    assert!(consented.insights().iter().any(|item| {
        matches!(
            item.body,
            PatternBody::Group { .. } | PatternBody::Flow { .. } | PatternBody::Recurs { .. }
        ) && item.status == InsightStatus::Withdrawn
            && item.observation_ids.iter().any(|id| id == "c1")
    }));
    assert!(
        consented
            .applicable(10)
            .iter()
            .all(|item| !item.observation_ids.iter().any(|id| id == "c1"))
    );

    let mut expiring = MiningLog::default();
    record_all(
        &mut expiring,
        vec![
            draft("e1", "e", 1, "research", ConsentScope::Local),
            draft("e2", "e", 2, "report", ConsentScope::Local),
            draft("f1", "f", 1, "research", ConsentScope::Local),
            draft("f2", "f", 2, "report", ConsentScope::Local),
        ],
    );
    expiring.discover(10, Floor::new(Ratio::new(1, 1), 2), Some(15));
    assert!(
        expiring
            .applicable(14)
            .iter()
            .any(|item| item.status == InsightStatus::Candidate)
    );
    assert_eq!(expiring.applicable(15).len(), 0);
    assert_eq!(expiring.insights()[0].status, InsightStatus::Expired);

    expiring.supersede_source("source-e", 2);
    // Already expired, so superseding does not make it applicable.
    assert_eq!(expiring.applicable(16).len(), 0);
}

#[test]
fn reasoning_and_snapshots_are_not_history_and_plugins_cannot_widen_consent() {
    let mut log = MiningLog::default();
    let mut secret = draft("s1", "s", 1, "research", ConsentScope::Local);
    secret.reasoning = Some("the private plan was to hide the invoice".into());
    assert_eq!(log.record(secret), Err(MiningError::PrivateReasoning));
    assert_eq!(log.observations().len(), 0);
    log.record(draft("s1", "s", 1, "research", ConsentScope::Local))
        .expect("stored");
    let stored = serde_json::to_string(log.observations()).expect("json");
    assert!(!stored.contains("private plan"));
    assert_eq!(
        import_activity_snapshot("step: thought about the invoice"),
        Err(MiningError::SnapshotsAreNotHistory)
    );
    assert_eq!(log.observations().len(), 1);

    let ask = HostQuery {
        text: String::new(),
        include_excluded: true,
        other_plugin: None,
        experience: None,
    };
    assert_eq!(
        clamp_plugin_consent("io.example.fixture", &ask),
        Err(MiningError::Refused)
    );
    let foreign = HostQuery {
        text: String::new(),
        include_excluded: false,
        other_plugin: Some("io.example.other".into()),
        experience: None,
    };
    assert_eq!(
        log.answer("io.example.fixture", &foreign, 1),
        Err(MiningError::Refused)
    );
}

#[test]
fn a_plugin_query_returns_measures_for_its_own_scope_only() {
    let mut log = MiningLog::default();
    record_all(
        &mut log,
        vec![
            plugin_draft(
                "a1",
                "a",
                1,
                "research",
                "io.example.fixture",
                PluginKind::Code,
                Outcome::Success,
            ),
            plugin_draft(
                "a2",
                "a",
                2,
                "report",
                "io.example.fixture",
                PluginKind::Code,
                Outcome::Success,
            ),
            plugin_draft(
                "b1",
                "b",
                1,
                "research",
                "io.example.fixture",
                PluginKind::Workspace,
                Outcome::Failure,
            ),
            plugin_draft(
                "b2",
                "b",
                2,
                "report",
                "io.example.fixture",
                PluginKind::Workspace,
                Outcome::Success,
            ),
            plugin_draft(
                "c1",
                "c",
                1,
                "secret",
                "io.example.other",
                PluginKind::Instruction,
                Outcome::Success,
            ),
            plugin_draft(
                "c2",
                "c",
                2,
                "secret",
                "io.example.other",
                PluginKind::Instruction,
                Outcome::Success,
            ),
        ],
    );
    let answer = log
        .answer(
            "io.example.fixture",
            &HostQuery {
                text: "report".into(),
                include_excluded: false,
                other_plugin: None,
                experience: Some("research".into()),
            },
            20,
        )
        .expect("answer");
    assert_ne!(answer.patterns.len(), 0);
    let encoded = serde_json::to_string(&answer).expect("json");
    assert!(!encoded.contains("secret"));
    assert!(!encoded.contains("c1"));
    assert!(!encoded.contains("source"));
    for pattern in &answer.patterns {
        assert_eq!(pattern.status, "candidate");
        assert!(pattern.support.contains('/'));
    }
    assert!(
        answer.patterns.iter().any(|pattern| {
            matches!(
                pattern.algorithm.as_str(),
                "group" | "flow" | "rhythm" | "unusual"
            )
        }),
        "a plugin sees measures for the further insights too"
    );
    let experience = answer.experience.expect("counts");
    assert_eq!(experience.activity, "research");
    assert_eq!(experience.succeeded, 1);
    assert_eq!(experience.failed, 1);
}

fn local(id: &str, run: &str, at_ms: u64, activity: &str) -> ObservationDraft {
    draft(id, run, at_ms, activity, ConsentScope::Local)
}

fn failed(id: &str, run: &str, at_ms: u64, activity: &str) -> ObservationDraft {
    ObservationDraft {
        outcome: Outcome::Failure,
        ..local(id, run, at_ms, activity)
    }
}

#[test]
fn groups_unusual_rhythm_and_flow_meet_the_floor_and_skip_weaker_cases() {
    let mut log = MiningLog::default();
    let mut drafts = Vec::new();
    for (index, run) in ["a", "b", "c"].iter().enumerate() {
        let at = index as u64 * 10;
        drafts.push(local(&format!("{run}-research"), run, at, "research"));
        drafts.push(local(&format!("{run}-report"), run, at + 1, "report"));
    }
    record_all(&mut log, drafts);
    log.discover(100, Floor::new(Ratio::new(1, 2), 2), None);
    let group = log
        .insights()
        .iter()
        .find(|insight| matches!(insight.body, PatternBody::Group { .. }))
        .expect("group");
    match &group.body {
        PatternBody::Group {
            members,
            similarity,
        } => {
            assert_eq!(members.as_slice(), ["report", "research"]);
            assert_eq!(*similarity, Ratio::new(1, 1));
        }
        _ => unreachable!("group"),
    }
    assert!(group.observation_ids.iter().any(|id| id == "a-research"));

    let mut weak = MiningLog::default();
    record_all(
        &mut weak,
        vec![
            local("w1", "w", 1, "research"),
            local("w2", "w", 2, "report"),
            local("x1", "x", 1, "research"),
        ],
    );
    weak.discover(10, Floor::new(Ratio::new(1, 2), 2), None);
    assert!(
        weak.insights()
            .iter()
            .all(|insight| !matches!(insight.body, PatternBody::Group { .. }))
    );

    let mut odd = MiningLog::default();
    record_all(
        &mut odd,
        vec![
            local("s1", "s1", 1, "research"),
            local("s2", "s2", 2, "research"),
            local("s3", "s3", 3, "research"),
            local("s4", "s4", 4, "research"),
            failed("t1", "t1", 5, "typo"),
            failed("t2", "t2", 6, "typo"),
        ],
    );
    odd.discover(20, Floor::new(Ratio::new(1, 2), 2), None);
    let unusual = odd
        .insights()
        .iter()
        .find(|insight| matches!(insight.body, PatternBody::Unusual { .. }))
        .expect("unusual");
    match &unusual.body {
        PatternBody::Unusual { activity, contrast } => {
            assert_eq!(activity, "typo");
            assert_eq!(*contrast, Ratio::new(1, 1));
        }
        _ => unreachable!("unusual"),
    }
    assert!(unusual.observation_ids.iter().any(|id| id == "t1"));
    let mut mild = MiningLog::default();
    record_all(
        &mut mild,
        vec![
            local("m1", "m1", 1, "research"),
            local("m2", "m2", 2, "research"),
            failed("m3", "m3", 3, "typo"),
        ],
    );
    mild.discover(10, Floor::new(Ratio::new(1, 2), 2), None);
    assert!(
        mild.insights()
            .iter()
            .all(|insight| !matches!(insight.body, PatternBody::Unusual { .. }))
    );

    let mut beat = MiningLog::default();
    record_all(
        &mut beat,
        vec![
            local("p1", "p1", 1, "plan"),
            failed("p2", "p2", 2, "plan"),
            local("p3", "p3", 3, "plan"),
            local("q1", "q1", 1, "research"),
            local("q2", "q2", 2, "research"),
            local("q3", "q3", 4, "research"),
        ],
    );
    beat.discover(30, Floor::new(Ratio::new(1, 2), 2), None);
    assert!(beat.insights().iter().any(|insight| matches!(
        &insight.body,
        PatternBody::Recurs { activity, .. } if activity == "plan"
    )));
    assert!(beat.insights().iter().any(|insight| matches!(
        &insight.body,
        PatternBody::Changed { activity, measure }
            if activity == "plan" && *measure == Ratio::new(1, 1)
    )));
    let mut quiet = MiningLog::default();
    record_all(
        &mut quiet,
        vec![
            local("o1", "o1", 0, "archive"),
            local("o2", "o2", 10, "archive"),
            local("n1", "n1", 1_000, "review"),
        ],
    );
    quiet.discover(2_000, Floor::new(Ratio::new(1, 2), 2), None);
    assert!(quiet.insights().iter().any(|insight| matches!(
        &insight.body,
        PatternBody::OutOfDate { activity, .. } if activity == "archive"
    )));
    let mut steady = MiningLog::default();
    record_all(
        &mut steady,
        vec![
            local("y1", "y1", 1, "research"),
            local("y2", "y2", 2, "report"),
        ],
    );
    steady.discover(10, Floor::new(Ratio::new(1, 2), 2), None);
    assert!(steady.insights().iter().all(|insight| !matches!(
        insight.body,
        PatternBody::Changed { .. } | PatternBody::OutOfDate { .. }
    )));
    let mut once = MiningLog::default();
    record_all(&mut once, vec![local("z1", "z1", 1, "note")]);
    once.discover(10, Floor::new(Ratio::new(1, 2), 2), None);
    assert!(
        once.insights()
            .iter()
            .all(|insight| !matches!(insight.body, PatternBody::Recurs { .. }))
    );

    let flow_runs = [
        vec![
            ("research".into(), "you".into()),
            ("generate".into(), "you".into()),
            ("review".into(), "you".into()),
        ],
        vec![
            ("research".into(), "you".into()),
            ("validate".into(), "you".into()),
            ("generate".into(), "you".into()),
            ("review".into(), "you".into()),
        ],
        vec![
            ("research".into(), "you".into()),
            ("generate".into(), "you".into()),
            ("review".into(), "you".into()),
        ],
    ];
    let floor = Floor::new(Ratio::new(2, 3), 2);
    let sequences = [
        vec![
            "research".into(),
            "validate".into(),
            "generate".into(),
            "review".into(),
        ],
        vec![
            "research".into(),
            "validate".into(),
            "generate".into(),
            "review".into(),
        ],
        vec!["research".into(), "generate".into(), "review".into()],
    ];
    let first_sequences = sequence::mine(&sequences, floor);
    let second_sequences = sequence::mine(&sequences, floor);
    assert_eq!(first_sequences, second_sequences);
    let first_flow = flow::mine(&flow_runs, floor);
    let second_flow = flow::mine(&flow_runs, floor);
    assert_eq!(first_flow, second_flow);
    let usual = first_flow
        .iter()
        .find(|pattern| pattern.steps == ["research", "generate", "review"])
        .expect("gapped flow");
    assert_eq!(usual.support, Ratio::new(1, 1));
    assert_eq!(usual.middle.as_deref(), Some("generate"));
    assert!(usual.middle_links >= 2);
    assert!(
        first_flow
            .iter()
            .all(|pattern| pattern.steps != ["review", "generate", "research"])
    );

    let mut ordered = MiningLog::default();
    for (index, run) in ["f1", "f2", "f3"].iter().enumerate() {
        let at = index as u64 * 10;
        record_all(
            &mut ordered,
            vec![
                local(&format!("{run}-research"), run, at, "research"),
                local(&format!("{run}-generate"), run, at + 1, "generate"),
                local(&format!("{run}-review"), run, at + 2, "review"),
            ],
        );
    }
    ordered.discover(100, floor, None);
    let again = ordered.insights().to_vec();
    ordered.discover(100, floor, None);
    assert_eq!(ordered.insights(), again.as_slice());
    let body = ordered
        .insights()
        .iter()
        .find(|insight| matches!(insight.body, PatternBody::Flow { .. }))
        .expect("flow")
        .body
        .clone();
    match body {
        PatternBody::Flow {
            steps,
            middle,
            support,
            ..
        } => {
            assert_eq!(steps, ["research", "generate", "review"]);
            assert_eq!(middle.as_deref(), Some("generate"));
            assert_eq!(support, Ratio::new(1, 1));
        }
        _ => unreachable!("flow"),
    }
    let mut rare = MiningLog::default();
    record_all(
        &mut rare,
        vec![
            local("r1", "r1", 1, "research"),
            local("r2", "r1", 2, "generate"),
            local("r3", "r1", 3, "review"),
        ],
    );
    rare.discover(10, Floor::new(Ratio::new(1, 2), 2), None);
    assert!(
        rare.insights()
            .iter()
            .all(|insight| !matches!(insight.body, PatternBody::Flow { .. }))
    );
}

#[test]
fn suggestions_stay_local_until_a_helper_is_confirmed() {
    let mut log = MiningLog::default();
    for (index, run) in ["a", "b"].iter().enumerate() {
        let at = index as u64 * 10;
        record_all(
            &mut log,
            vec![
                local(&format!("{run}-research"), run, at, "research"),
                local(&format!("{run}-report"), run, at + 1, "report"),
            ],
        );
    }
    record_all(
        &mut log,
        vec![
            local("letter-1", "h1", 30, "write-letter"),
            local("letter-2", "h2", 40, "write-letter"),
            failed("sheet-1", "h3", 50, "spreadsheet"),
        ],
    );
    let report = log.present_with(80, "", &["write-letter".into(), "spreadsheet".into()]);
    assert!(!report.starts_training);
    assert!(!report.leaves_computer);
    assert_eq!(log.facts_written(), 0);
    let name = report.offer.expect("offered helper");
    let mut catalog = crate::skills::SkillCatalog::default();
    assert!(catalog.find(&name).is_none());
    let unconfirmed = HelperProposal {
        name: name.clone(),
        title: "Help with research, then report".into(),
        description: "When research happens, continue with report.".into(),
        example: format!("/{name} Continue from my research"),
        observation_ids: vec!["a-research".into()],
        confirmed: false,
    };
    assert_eq!(
        insert_confirmed(&mut catalog, &unconfirmed),
        Err(MiningError::NotASkill)
    );
    assert!(catalog.find(&name).is_none());
    assert_eq!(
        store_as_fact(&log.insights()[0]),
        Err(MiningError::NotAFact)
    );
    let confirmed = log.confirm_named(&name).expect("explicit confirm");
    assert!(confirmed.confirmed);
    insert_confirmed(&mut catalog, &confirmed).expect("added");
    assert!(catalog.find(&name).is_some());
    assert_eq!(log.facts_written(), 0);
    assert!(!log.suggestion_effects().starts_training);
    assert!(!log.suggestion_effects().leaves_computer);

    let choice = log
        .recommendation(&["write-letter".into(), "spreadsheet".into()])
        .expect("try first");
    assert_eq!(choice.helper, "write-letter");
    assert_eq!(choice.succeeded, 2);
    assert_eq!(choice.failed, 0);
    assert!(choice.succeeded > 0);

    let mut taught = MiningLog::default();
    let mut ready = local("ready-1", "late", 100, "read");
    ready.source_refs = vec![SourceRef {
        id: "recipes".into(),
        revision: 1,
    }];
    let mut ready_again = local("ready-2", "late", 110, "read");
    ready_again.source_refs = vec![SourceRef {
        id: "recipes".into(),
        revision: 1,
    }];
    let mut weak = failed("weak-1", "late", 120, "check");
    weak.source_refs = vec![SourceRef {
        id: "draft".into(),
        revision: 1,
    }];
    let mut weak_again = failed("weak-2", "late", 130, "check");
    weak_again.source_refs = vec![SourceRef {
        id: "draft".into(),
        revision: 1,
    }];
    let mut old = local("old-1", "early", 0, "read");
    old.source_refs = vec![SourceRef {
        id: "old-letter".into(),
        revision: 1,
    }];
    let mut old_again = local("old-2", "early-2", 10, "read");
    old_again.source_refs = vec![SourceRef {
        id: "old-letter".into(),
        revision: 1,
    }];
    let mut once = local("once-1", "late", 140, "read");
    once.source_refs = vec![SourceRef {
        id: "once".into(),
        revision: 1,
    }];
    record_all(
        &mut taught,
        vec![ready, ready_again, weak, weak_again, old, old_again, once],
    );
    let labels = taught.teaching();
    assert!(
        labels
            .iter()
            .any(|label| { label.source_id == "recipes" && label.mark == TeachingMark::Ready })
    );
    assert!(
        labels
            .iter()
            .any(|label| { label.source_id == "draft" && label.mark == TeachingMark::Weak })
    );
    assert!(
        labels.iter().any(|label| {
            label.source_id == "old-letter" && label.mark == TeachingMark::OutOfDate
        })
    );
    assert!(labels.iter().all(|label| label.source_id != "once"));
    assert!(!taught.suggestion_effects().starts_training);
    assert!(!taught.suggestion_effects().leaves_computer);
    assert_eq!(taught.facts_written(), 0);
}

/// The implementation reference is the page the documentation index lists, and
/// its limits are the constants this crate mines with.
#[test]
fn the_reference_matches_the_limits_the_app_uses() {
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let index = std::fs::read_to_string(root.join("docs/README.md")).expect("documentation index");
    let section = implementation_section(&index);
    assert!(
        section.contains("](data-mining.md)"),
        "Understand the implementation must link the mining reference"
    );
    let reference = std::fs::read_to_string(root.join("docs/data-mining.md")).expect("reference");

    assert!(reference.contains(NOTHING_FOUND));
    assert!(reference.contains(LOOKING));
    assert!(reference.contains(COULD_NOT_LOOK));
    let refused = MiningError::Refused.to_string();
    assert!(
        refused.contains("cannot widen"),
        "the refusal the app shows must say it cannot widen"
    );
    assert!(
        reference.contains(&refused),
        "reference must quote the widen refusal: {refused}"
    );

    assert!(reference.contains(&format!(
        "The log keeps at most {MAX_OBSERVATIONS} observations"
    )));
    assert!(reference.contains(&format!("A report keeps at most {MAX_PATTERNS} patterns")));
    assert!(reference.contains(&format!(
        "An activity name is at most {MAX_ACTIVITY_BYTES} bytes"
    )));

    let steps = named_usize(include_str!("sequence.rs"), "MAX_STEPS");
    assert!(reference.contains(&format!("at most {steps} steps")));

    let floors = product_floors(include_str!("mod.rs"));
    assert_eq!(
        floors.len(),
        2,
        "present_with and answer each set the product floor"
    );
    assert!(
        floors.iter().all(|floor| *floor == floors[0]),
        "the two product floors must stay the same"
    );
    let (numerator, denominator, minimum) = floors[0];
    assert!(reference.contains(&format!(
        "support {numerator}/{denominator} and at least {minimum} supporting runs"
    )));
    assert!(reference.contains("A plugin `answer` does not call `discover`"));
    assert!(
        reference.contains(
            "If two helpers share the highest success count, there is no recommendation."
        )
    );
    assert!(!reference.contains("ties on success break toward fewer failures"));
}

#[test]
fn a_plugin_answer_leaves_stored_candidates_in_place() {
    let mut log = MiningLog::default();
    let mut drafts = Vec::new();
    for (index, run) in ["a", "b"].iter().enumerate() {
        let at = index as u64 * 10;
        drafts.push(plugin_draft(
            &format!("{run}-research"),
            run,
            at,
            "research",
            "io.example.fixture",
            PluginKind::Code,
            Outcome::Success,
        ));
        drafts.push(plugin_draft(
            &format!("{run}-report"),
            run,
            at + 1,
            "report",
            "io.example.fixture",
            PluginKind::Code,
            Outcome::Success,
        ));
    }
    record_all(&mut log, drafts);
    log.discover(20, Floor::new(Ratio::new(1, 5), 2), None);
    let stored = log.insights().to_vec();
    assert!(
        stored.iter().any(|insight| {
            matches!(
                &insight.body,
                PatternBody::Association { support, .. } if *support == Ratio::new(1, 1)
            )
        }),
        "two runs store research => report at 2/2"
    );
    record_all(
        &mut log,
        vec![plugin_draft(
            "c-research",
            "c",
            30,
            "research",
            "io.example.fixture",
            PluginKind::Code,
            Outcome::Success,
        )],
    );
    let answer = log
        .answer(
            "io.example.fixture",
            &HostQuery {
                text: String::new(),
                include_excluded: false,
                other_plugin: None,
                experience: None,
            },
            40,
        )
        .expect("plugin answer");
    assert_ne!(answer.patterns.len(), 0);
    assert_eq!(
        log.insights(),
        stored.as_slice(),
        "answer mines a reply and leaves the stored candidates unchanged"
    );
}

#[test]
fn equal_successes_recommend_nobody() {
    let mut log = MiningLog::default();
    record_all(
        &mut log,
        vec![
            local("l1", "a", 1, "write-letter"),
            local("l2", "b", 2, "write-letter"),
            local("s1", "c", 3, "spreadsheet"),
            local("s2", "d", 4, "spreadsheet"),
            failed("s3", "e", 5, "spreadsheet"),
        ],
    );
    let helpers = ["spreadsheet".to_owned(), "write-letter".to_owned()];
    assert!(
        log.recommendation(&helpers).is_none(),
        "the same success count is no recommendation, even when one helper failed less"
    );
}

fn implementation_section(index: &str) -> &str {
    let start = index
        .find("## Understand the implementation")
        .expect("implementation section");
    let rest = &index[start..];
    match rest[3..].find("\n## ") {
        Some(offset) => &rest[..offset + 3],
        None => rest,
    }
}

fn named_usize(source: &str, name: &str) -> usize {
    let marker = format!("const {name}: usize = ");
    let after = source
        .split(&marker)
        .nth(1)
        .unwrap_or_else(|| panic!("missing {name}"));
    let digits: String = after.chars().take_while(char::is_ascii_digit).collect();
    digits
        .parse()
        .unwrap_or_else(|_| panic!("{name} is not a usize"))
}

fn product_floors(source: &str) -> Vec<(u64, u64, u64)> {
    let marker = "Floor::new(Ratio::new(";
    let mut floors = Vec::new();
    let mut rest = source;
    while let Some(start) = rest.find(marker) {
        let after = &rest[start + marker.len()..];
        let pair_end = after
            .find(')')
            .unwrap_or_else(|| panic!("product floor ratio"));
        let mut parts = after[..pair_end].split(',').map(str::trim);
        let numerator = parts
            .next()
            .unwrap_or_else(|| panic!("floor numerator"))
            .parse()
            .unwrap_or_else(|_| panic!("floor numerator"));
        let denominator = parts
            .next()
            .unwrap_or_else(|| panic!("floor denominator"))
            .parse()
            .unwrap_or_else(|_| panic!("floor denominator"));
        let tail = &after[pair_end + 1..];
        let minimum_end = tail
            .find(')')
            .unwrap_or_else(|| panic!("product floor minimum"));
        let minimum = tail[..minimum_end]
            .trim()
            .trim_start_matches(',')
            .trim()
            .parse()
            .unwrap_or_else(|_| panic!("floor minimum"));
        floors.push((numerator, denominator, minimum));
        rest = &tail[minimum_end + 1..];
    }
    floors
}

/// The sentences are for a person. Figures and words of the trade are for
/// plugins, and the log's own names are never shown.
#[test]
fn what_was_found_is_said_in_words_a_person_knows() {
    let mut log = MiningLog::default();
    for run in 0..4_u64 {
        let id = format!("run-{run}");
        for (at, activity) in [(0, "agent-turn"), (1, "write-letter"), (2, "saved-work")] {
            // The last run stops early, so not everything is "every time".
            if run == 3 && activity == "saved-work" {
                continue;
            }
            log.record(local(
                &format!("{id}-{activity}"),
                &id,
                run * 100 + at,
                activity,
            ))
            .expect("recorded");
        }
    }
    let report = log.present(10_000, "");
    for jargon in [
        "support ",
        "confidence",
        "lift",
        "similarity",
        "contrast",
        "candidate",
        "agent-turn",
        "saved-work",
        "1/1",
        "3/4",
    ] {
        assert!(
            !report.message.contains(jargon),
            "{jargon}: {}",
            report.message
        );
    }
    assert!(
        report
            .message
            .contains("Chatting with Sovra often shows up with write letter, every time."),
        "{}",
        report.message
    );
    assert!(report.message.contains("about 8 times out of 10"));
    for line in report.message.lines() {
        // The name of saved work is the person's own, and stays as they wrote it.
        let begins_with_a_name = line.starts_with("source-run-");
        assert!(
            begins_with_a_name
                || line
                    .chars()
                    .next()
                    .is_some_and(|first| !first.is_lowercase()),
            "{line}"
        );
    }

    // The offer says what the helper would do, and can be shown on its own.
    let offer = offer_line(&report.message).expect("a helper is offered");
    assert!(offer.contains("When chatting with Sovra happens, continue with"));
    assert!(offer.contains("not added until you choose Add this helper"));
    assert!(offer_line(NOTHING_FOUND).is_none());
}

#[test]
fn a_helper_to_try_first_is_counted_in_plain_words() {
    let said = |succeeded, failed| {
        try_first_sentence(&TryFirst {
            helper: "write-letter".into(),
            succeeded,
            failed,
        })
    };
    assert_eq!(
        said(1, 0),
        "Try write-letter first. It succeeded once and never failed."
    );
    assert_eq!(
        said(3, 1),
        "Try write-letter first. It succeeded 3 times and failed once."
    );
}

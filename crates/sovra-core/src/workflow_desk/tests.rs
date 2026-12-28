use super::*;
use crate::workflows::{
    ActionName, DoStep, EndedEarly, FindingKind, Input, Limits, Place, SequenceRef, Severity, Slot,
    Step, TrialResult, TryEnd, Value, WaitFor, WaitStep, WhyEarly, WideningKind, builtin_actions,
};

// ---------------------------------------------------------------------------
// Building workflows and edits
// ---------------------------------------------------------------------------

pub(super) fn id() -> WorkflowId {
    WorkflowId::from("art-1-0")
}

fn act(name: &str, action: &str, inputs: &[(&str, &str)]) -> Step {
    Step::Do(DoStep {
        id: StepId::from(name),
        action: ActionName::from(action),
        connection: None,
        inputs: inputs
            .iter()
            .map(|(input, text)| ((*input).to_owned(), Input::Value(Value::text(*text))))
            .collect(),
    })
}

fn say(name: &str, text: &str) -> Step {
    act(name, "chat.say", &[("text", text)])
}

fn notify(name: &str) -> Step {
    act(
        name,
        "notify.show",
        &[("title", "Done"), ("text", "It is done")],
    )
}

pub(super) fn add(index: usize, step: Step) -> Edit {
    Edit::AddStep {
        at: Slot::new(SequenceRef::Top, index),
        step,
    }
}

fn rename(title: &str) -> Edit {
    Edit::Rename {
        title: Some(title.to_owned()),
        description: None,
    }
}

/// A workflow with one step that says something in its chat. It is ready.
fn says_hello() -> Definition {
    let draft = Definition::draft(id(), "Say hello");
    apply_edits(&draft, &[add(0, say("hello", "Hello"))], &builtin_actions())
        .expect("a first step is accepted")
        .definition
}

pub(super) fn kept(definition: &Definition, at: i64) -> ArtifactVersion {
    ArtifactVersion {
        content: saved_text(definition).expect("a workflow can be written"),
        saved_at: Timestamp(at),
    }
}

pub(super) fn view_of(
    definition: &Definition,
    record: &DeskRecord,
    versions: &[ArtifactVersion],
) -> WorkflowView {
    let catalogue = builtin_actions();
    let zone = LocalZone::utc();
    let proposals: Vec<Proposal> = record
        .proposals
        .iter()
        .filter_map(|stored| evaluate_proposal(stored, definition, &catalogue, &zone).ok())
        .collect();
    view(
        &ViewParts {
            definition,
            record,
            versions,
            proposals: &proposals,
            can_undo: false,
            can_redo: false,
            created_at: Timestamp(1),
            updated_at: Timestamp(2),
            now: Timestamp(2),
        },
        &catalogue,
        &zone,
    )
}

/// Whether a date is over changes with the day, so the check of the workflow
/// alone cannot say it: the view does, for a window and for a phone.
#[test]
fn a_view_says_that_a_date_the_workflow_waits_for_is_over() {
    let mut definition = says_hello();
    let waits = |at| {
        Step::Wait(WaitStep {
            id: StepId::from("pause"),
            wait: WaitFor::Until {
                at: Timestamp(at),
                at_most_ms: 60_000,
            },
        })
    };
    let findings = |definition: &Definition| {
        let versions = [kept(definition, 1)];
        view_of(definition, &DeskRecord::default(), &versions)
            .report
            .findings
    };
    // `view_of` looks at the second thousandth of 1970.
    definition.steps.insert(0, waits(30_000));
    assert_eq!(findings(&definition), []);
    definition.steps[0] = waits(1);
    let found = findings(&definition);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].severity, Severity::Warning);
    assert!(
        found[0]
            .message
            .ends_with("That is over, so a run does not wait there at all.")
    );
}

// ---------------------------------------------------------------------------
// Who may change what
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Expect {
    Applied,
    Waits,
    Refused,
}

/// The whole table: who proposes, whether the change widens, whether the
/// workflow has ever been turned on, and whether the checked edits take it.
#[test]
fn who_proposes_what_it_widens_and_whether_it_was_ever_on_decide_what_happens() {
    let catalogue = builtin_actions();
    let working = says_hello();
    let widening = [add(1, notify("tell"))];
    let plain = [rename("Say hello nicely")];
    let not_there = [Edit::RemoveStep {
        step: StepId::from("nobody"),
    }];
    // A widening change the checked edits refuse: the step is new and so is
    // its action, and the name is taken.
    let widening_and_refused = [add(1, act("hello", "notify.show", &[]))];
    let (person, helper) = (Proposer::Person, Proposer::Helper);
    let (never, has_been) = (Used::Never, Used::HasBeen);
    let table: [(Proposer, Used, &[Edit], bool, Expect); 16] = [
        // The person: made at once, whatever it widens, on or never on.
        (person, never, &plain, false, Expect::Applied),
        (person, never, &widening, true, Expect::Applied),
        (person, has_been, &plain, false, Expect::Applied),
        (person, has_been, &widening, true, Expect::Applied),
        // The helper, on a workflow that was never turned on: made at once.
        (helper, never, &plain, false, Expect::Applied),
        (helper, never, &widening, true, Expect::Applied),
        // The helper, on one that has been turned on: a widening waits.
        (helper, has_been, &plain, false, Expect::Applied),
        (helper, has_been, &widening, true, Expect::Waits),
        // What the checked edits refuse is refused for everyone, everywhere.
        (person, never, &not_there, false, Expect::Refused),
        (person, has_been, &not_there, false, Expect::Refused),
        (helper, never, &not_there, false, Expect::Refused),
        (helper, has_been, &not_there, false, Expect::Refused),
        (person, never, &widening_and_refused, false, Expect::Refused),
        (
            person,
            has_been,
            &widening_and_refused,
            false,
            Expect::Refused,
        ),
        (helper, never, &widening_and_refused, false, Expect::Refused),
        (
            helper,
            has_been,
            &widening_and_refused,
            false,
            Expect::Refused,
        ),
    ];
    for (by, used, edits, widens, expect) in table {
        let decision = decide(&working, edits, by, used, 0, &catalogue);
        let got = match &decision {
            Decision::Apply(applied) => {
                assert_eq!(
                    !applied.widens.is_empty(),
                    widens,
                    "{by:?} {used:?} {edits:?}"
                );
                Expect::Applied
            }
            Decision::Wait(applied) => {
                assert_ne!(applied.widens, Vec::new(), "only a widening change waits");
                Expect::Waits
            }
            Decision::Refuse(refusal) => {
                assert_eq!(refusal.by, by);
                assert_eq!(refusal.asked, Asked::Edit);
                assert_ne!(refusal.reasons, Vec::<String>::new());
                assert!(refusal.kind.is_some(), "the checker's own refusal");
                Expect::Refused
            }
        };
        assert_eq!(got, expect, "{by:?} {used:?} {edits:?}");
    }
}

#[test]
fn a_workflow_counts_as_used_from_its_first_turn_on_and_stays_so_when_off() {
    let mut record = DeskRecord::default();
    assert_eq!(record.used(), Used::Never);
    record.add_proposal(vec![Edit::Tidy], Timestamp(1));
    record.note_change(Proposer::Helper, &PersonAt::ThisComputer);
    assert_eq!(record.used(), Used::Never, "only turning on makes it used");
    record.turn_on(says_hello().hash(), 0, PersonAt::ThisComputer, Timestamp(2));
    assert_eq!(record.used(), Used::HasBeen);
    record.turn_off(PersonAt::ThisComputer, Timestamp(20));
    assert_eq!(
        record.used(),
        Used::HasBeen,
        "off, with a version that was in use: the helper still waits"
    );
}

#[test]
fn a_never_on_workflow_says_when_the_helper_built_parts_of_it() {
    let working = says_hello();
    let mut record = DeskRecord::default();
    assert!(!view_of(&working, &record, &[]).helper_built);
    record.note_change(Proposer::Person, &PersonAt::ThisComputer);
    assert!(
        !view_of(&working, &record, &[]).helper_built,
        "the person's own"
    );
    record.note_change(Proposer::Helper, &PersonAt::ThisComputer);
    assert!(view_of(&working, &record, &[]).helper_built);

    // Keeping a version starts "who changed it since" afresh. The helper's
    // part is still said, from the version's note.
    let versions = [kept(&working, 5)];
    record.note_version(0, Timestamp(5), working.hash(), Vec::new(), KeptWhy::Asked);
    assert_eq!(record.since_version, Authors::default());
    assert!(view_of(&working, &record, &versions).helper_built);

    // Once the person has turned it on, they have read what it can do, and
    // from then on a helper's widening change waits for them.
    record.turn_on(working.hash(), 0, PersonAt::ThisComputer, Timestamp(6));
    assert!(!view_of(&working, &record, &versions).helper_built);
    record.note_change(Proposer::Helper, &PersonAt::ThisComputer);
    assert!(!view_of(&working, &record, &versions).helper_built);
}

#[test]
fn the_persons_widening_change_says_what_it_widens() {
    let decision = decide(
        &says_hello(),
        &[add(1, notify("tell"))],
        Proposer::Person,
        Used::HasBeen,
        0,
        &builtin_actions(),
    );
    let Decision::Apply(applied) = decision else {
        panic!("the person's own change is made: {decision:?}");
    };
    assert!(
        applied
            .widens
            .iter()
            .any(|widening| widening.kind == WideningKind::NewAction)
    );
}

#[test]
fn only_so_many_of_the_helpers_suggestions_wait_at_once() {
    let catalogue = builtin_actions();
    let working = says_hello();
    let widening = [add(1, notify("tell"))];
    for waiting in 0..MAX_PROPOSALS {
        assert!(matches!(
            decide(
                &working,
                &widening,
                Proposer::Helper,
                Used::HasBeen,
                waiting,
                &catalogue
            ),
            Decision::Wait(_)
        ));
    }
    let Decision::Refuse(refusal) = decide(
        &working,
        &widening,
        Proposer::Helper,
        Used::HasBeen,
        MAX_PROPOSALS,
        &catalogue,
    ) else {
        panic!("one more than may wait is refused");
    };
    assert_eq!(refusal.kind, None, "the desk's own refusal");
    assert!(refusal.words().contains("already waiting"));
    assert!(refusal.fix.is_some());
    // A change that widens nothing is still made, however many wait.
    assert!(matches!(
        decide(
            &working,
            &[rename("Hello")],
            Proposer::Helper,
            Used::HasBeen,
            MAX_PROPOSALS,
            &catalogue
        ),
        Decision::Apply(_)
    ));
    // The person is never held up by the helper's suggestions.
    assert!(matches!(
        decide(
            &working,
            &widening,
            Proposer::Person,
            Used::HasBeen,
            MAX_PROPOSALS,
            &catalogue
        ),
        Decision::Apply(_)
    ));
    // Nor is the helper, on a workflow that was never turned on.
    assert!(matches!(
        decide(
            &working,
            &widening,
            Proposer::Helper,
            Used::Never,
            MAX_PROPOSALS,
            &catalogue
        ),
        Decision::Apply(_)
    ));
}

#[test]
fn an_empty_change_and_one_that_is_too_long_are_refused() {
    let catalogue = builtin_actions();
    let working = says_hello();
    for by in [Proposer::Person, Proposer::Helper] {
        let Decision::Refuse(refusal) = decide(&working, &[], by, Used::Never, 0, &catalogue)
        else {
            panic!("nothing to change is refused");
        };
        assert_eq!(refusal.reasons, ["There is nothing to change."]);
        let many = vec![Edit::Tidy; MAX_EDITS_PER_CHANGE + 1];
        let Decision::Refuse(refusal) = decide(&working, &many, by, Used::Never, 0, &catalogue)
        else {
            panic!("too many at once is refused");
        };
        assert!(refusal.words().contains("at most 200 together"));
    }
    let most = vec![Edit::Tidy; MAX_EDITS_PER_CHANGE];
    assert!(matches!(
        decide(
            &working,
            &most,
            Proposer::Person,
            Used::Never,
            0,
            &catalogue
        ),
        Decision::Apply(_)
    ));
}

#[test]
fn text_that_looks_like_a_key_is_refused_for_both() {
    let catalogue = builtin_actions();
    for by in [Proposer::Person, Proposer::Helper] {
        let Decision::Refuse(refusal) = decide(
            &says_hello(),
            &[add(1, say("leak", "sk-live-4f9a8b7c6d5e4f3a2b1c"))],
            by,
            Used::Never,
            0,
            &catalogue,
        ) else {
            panic!("a key is never taken into a workflow");
        };
        assert_eq!(refusal.kind, Some(RefusalKind::SecretLooking));
    }
}

// ---------------------------------------------------------------------------
// The helper cannot turn anything on
// ---------------------------------------------------------------------------

/// One of every command, with the person as its proposer where it has one.
fn every_command() -> Vec<DeskCommand> {
    let id = id();
    vec![
        DeskCommand::List,
        DeskCommand::Open { id: id.clone() },
        DeskCommand::CreateDraft {
            request_id: 1,
            title: "New".into(),
            description: String::new(),
            by: Proposer::Person,
            chat: None,
        },
        DeskCommand::ApplyEdits {
            id: id.clone(),
            edits: vec![Edit::Tidy],
            by: Proposer::Person,
            from: PersonAt::ThisComputer,
        },
        DeskCommand::AcceptProposal {
            id: id.clone(),
            proposal: ProposalId(0),
            seen: says_hello().hash(),
            by: PersonAt::ThisComputer,
        },
        DeskCommand::DeclineProposal {
            id: id.clone(),
            proposal: ProposalId(0),
        },
        DeskCommand::Undo { id: id.clone() },
        DeskCommand::Redo { id: id.clone() },
        DeskCommand::KeepVersion { id: id.clone() },
        DeskCommand::RestoreVersion {
            id: id.clone(),
            version: 0,
        },
        DeskCommand::TurnOn {
            id: id.clone(),
            seen: says_hello().hash(),
            by: PersonAt::ThisComputer,
            agreed: true,
        },
        DeskCommand::PutToUse {
            id: id.clone(),
            seen: says_hello().hash(),
            agreed: true,
            chat: None,
            by: PersonAt::ThisComputer,
        },
        DeskCommand::TurnOff {
            id: id.clone(),
            by: PersonAt::ThisComputer,
        },
        DeskCommand::LetTryRead {
            id: id.clone(),
            seen: says_hello().hash(),
        },
        DeskCommand::Delete {
            id,
            by: PersonAt::ThisComputer,
        },
        DeskCommand::ResolveFolder {
            request_id: 2,
            location: "/home/sam/Invoices".into(),
        },
    ]
}

pub(super) fn every_helper_request() -> Vec<HelperRequest> {
    vec![
        HelperRequest::List,
        HelperRequest::Open { id: id() },
        HelperRequest::CreateDraft {
            request_id: 7,
            title: "New".into(),
            description: "What it is for".into(),
            chat: None,
        },
        HelperRequest::ApplyEdits {
            id: id(),
            edits: vec![Edit::Tidy],
        },
    ]
}

/// A new kind of request has to be listed above, or this does not compile.
const fn listed(request: &HelperRequest) {
    match request {
        HelperRequest::List
        | HelperRequest::Open { .. }
        | HelperRequest::CreateDraft { .. }
        | HelperRequest::ApplyEdits { .. } => {}
    }
}

#[test]
fn nothing_the_helper_may_ask_turns_a_workflow_on_or_decides_for_the_person() {
    for request in every_helper_request() {
        listed(&request);
        let command = request.into_command();
        assert!(!command.person_only(), "{command:?}");
        match command {
            DeskCommand::List | DeskCommand::Open { .. } => {}
            DeskCommand::CreateDraft { by, .. } | DeskCommand::ApplyEdits { by, .. } => {
                assert_eq!(
                    by,
                    Proposer::Helper,
                    "a helper's change is marked as its own"
                );
            }
            DeskCommand::AcceptProposal { .. }
            | DeskCommand::DeclineProposal { .. }
            | DeskCommand::Undo { .. }
            | DeskCommand::Redo { .. }
            | DeskCommand::KeepVersion { .. }
            | DeskCommand::LetTryRead { .. }
            | DeskCommand::RestoreVersion { .. }
            | DeskCommand::TurnOn { .. }
            | DeskCommand::PutToUse { .. }
            | DeskCommand::TurnOff { .. }
            | DeskCommand::Delete { .. }
            | DeskCommand::ResolveFolder { .. } => {
                panic!("a helper has no way to ask for this")
            }
        }
    }
}

#[test]
fn everything_that_decides_or_puts_into_use_is_the_persons_alone() {
    let persons: Vec<bool> = every_command()
        .iter()
        .map(DeskCommand::person_only)
        .collect();
    assert_eq!(
        persons,
        [
            false, false, true, true, true, true, true, true, true, true, true, true, true, true,
            true, true
        ]
    );
}

#[test]
fn a_looked_up_folder_is_kept_by_its_request_and_only_so_many_are() {
    let mut state = DeskState::default();
    assert_eq!(state.folder(1), None);
    let answered = |request_id: u64, folder: Result<&str, &str>| DeskEvent::FolderResolved {
        request_id,
        folder: folder.map(str::to_owned).map_err(str::to_owned),
    };
    state.apply(&answered(1, Err("There is no folder at \"/gone\".")));
    assert_eq!(
        state.folder(1),
        Some(&Err("There is no folder at \"/gone\".".to_owned()))
    );
    // Asked again under the same number: the latest answer is the one kept.
    state.apply(&answered(1, Ok("/home/sam/Invoices")));
    assert_eq!(state.folder(1), Some(&Ok("/home/sam/Invoices".to_owned())));
    assert_eq!(state.folders.len(), 1);

    // Looking a folder up is no change to any workflow: nothing else moves.
    let before = DeskState {
        folders: Vec::new(),
        ..state.clone()
    };
    assert_eq!(before, DeskState::default());

    // Only the newest are kept.
    for request_id in 2..40 {
        state.apply(&answered(request_id, Ok("/home/sam/Paid")));
    }
    assert_eq!(state.folders.len(), MAX_FOLDER_ANSWERS);
    assert_eq!(state.folder(1), None);
    assert_eq!(state.folder(39), Some(&Ok("/home/sam/Paid".to_owned())));
    let kept: Vec<u64> = state
        .folders
        .iter()
        .map(|answer| answer.request_id)
        .collect();
    assert_eq!(kept, (32..40).collect::<Vec<u64>>());
}

/// On and off are not in a workflow, so no edit can reach them: the saved
/// form of a workflow has no part that says it.
#[test]
fn being_on_is_no_part_of_a_workflow_so_no_edit_can_set_it() {
    let working = says_hello();
    let saved = saved_text(&working).unwrap();
    let parts: serde_json::Value = serde_json::from_str(&saved).unwrap();
    let mut names: Vec<&str> = parts
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    names.sort_unstable();
    assert_eq!(
        names,
        ["id", "limits", "schema_version", "steps", "title", "when"]
    );
    // Turning on is written in the desk's record, and the workflow is the
    // same workflow before and after.
    let before = working.hash();
    let mut record = DeskRecord::default();
    record.turn_on(before, 0, PersonAt::ThisComputer, Timestamp(5));
    assert_eq!(working.hash(), before);
    assert_eq!(saved_text(&working).unwrap(), saved);
}

#[test]
fn what_a_person_made_is_kept_once_before_a_run_of_the_helpers_changes() {
    let working = says_hello();
    let mut record = DeskRecord::default();
    // Nobody has changed it since the last version: there is one already.
    assert!(!record.keeps_before(Proposer::Helper, &working));
    // The person's own change never needs one.
    record.note_change(Proposer::Person, &PersonAt::ThisComputer);
    assert!(!record.keeps_before(Proposer::Person, &working));
    assert!(record.keeps_before(Proposer::Helper, &working));

    // Once it is kept, the helper's changes bring no more versions.
    record.note_version(
        0,
        Timestamp(5),
        working.hash(),
        Vec::new(),
        KeptWhy::BeforeHelper,
    );
    for _ in 0..3 {
        assert!(!record.keeps_before(Proposer::Helper, &working));
        record.note_change(Proposer::Helper, &PersonAt::ThisComputer);
    }
    // Until the person has changed it again.
    record.note_change(Proposer::Person, &PersonAt::ThisComputer);
    assert!(record.keeps_before(Proposer::Helper, &working));

    // There is nothing to keep of a workflow with only a name.
    let named = Definition::draft(WorkflowId::from("w"), "Only a name");
    assert!(!record.keeps_before(Proposer::Helper, &named));
    let described = Definition {
        description: "What I want it to do".into(),
        ..named
    };
    assert!(record.keeps_before(Proposer::Helper, &described));
}

// ---------------------------------------------------------------------------
// Turning on
// ---------------------------------------------------------------------------

/// What stops `definition` being turned on once it has been tried as it is
/// and the try worked: everything but the rule about trying.
fn blockers(definition: &Definition, waiting: usize, seen: Option<DefinitionHash>) -> Vec<String> {
    let tried = Tried::new(definition.hash(), Timestamp(1), true, None);
    blockers_with(definition, waiting, seen, Some(&tried), None)
}

fn blockers_with(
    definition: &Definition,
    waiting: usize,
    seen: Option<DefinitionHash>,
    tried: Option<&Tried>,
    in_use: Option<DefinitionHash>,
) -> Vec<String> {
    let report = check(definition, &builtin_actions());
    texts(turn_on_blockers(&TurnOnFacts {
        report: &report,
        proposals_waiting: waiting,
        working: definition.hash(),
        seen,
        tried,
        in_use,
        can_try: true,
    }))
}

fn texts(reasons: Vec<TurnOnReason>) -> Vec<String> {
    reasons.into_iter().map(|reason| reason.text).collect()
}

/// One row of the turn-on table: what it is called, the try on record, the
/// version last turned on, and what stops turning on.
type TurnOnCase<'a> = (
    &'a str,
    Option<&'a Tried>,
    Option<DefinitionHash>,
    Vec<String>,
);

#[test]
fn a_workflow_is_turned_on_only_after_a_try_of_it_as_it_is_now_that_worked() {
    let working = says_hello();
    let hash = working.hash();
    let mut other = working.clone();
    other.title = "Another workflow".into();
    let other = other.hash();
    assert_ne!(hash, other);
    let at = Timestamp(9);
    let worked = Tried::new(hash, at, true, None);
    let failed = Tried::new(hash, at, false, Some("Step 2 was given nothing to read."));
    let failed_silently = Tried::new(hash, at, false, None);
    let ended_early = "The try ended early, because nobody answered \"Go ahead?\". Try it again and \
                       answer, to see the rest.";
    let not_answered = |problems: &[&str]| {
        Tried::of(
            &TrialResult {
                definition: hash,
                worked: false,
                ended_early: Some(EndedEarly {
                    why: WhyEarly::NobodyAnswered,
                    words: ended_early.to_owned(),
                }),
                problems: problems.iter().map(|&problem| problem.into()).collect(),
            },
            at,
        )
    };
    let unanswered = not_answered(&[]);
    assert_eq!(unanswered.end(), TryEnd::NobodyAnswered);
    let unanswered_and_failed = not_answered(&["A real run would stop at step 1. It is too late."]);
    assert_eq!(unanswered_and_failed.end(), TryEnd::DidNotWork);
    let of_another = Tried::new(other, at, true, None);
    let none: Vec<String> = Vec::new();
    let try_first = vec![TRY_IT_FIRST.to_owned()];

    // (the try on record, the version last turned on, what stops turning on)
    let table: [TurnOnCase<'_>; 10] = [
        ("never tried", None, None, try_first.clone()),
        ("tried and worked", Some(&worked), None, none.clone()),
        (
            "tried and failed",
            Some(&failed),
            None,
            vec![
                "The last try did not work: Step 2 was given nothing to read. Fix that and try \
                 again."
                    .to_owned(),
            ],
        ),
        (
            "tried and failed, with nothing said",
            Some(&failed_silently),
            None,
            vec!["The last try did not work. Fix what it showed and try again.".to_owned()],
        ),
        (
            "tried, and nobody answered its question",
            Some(&unanswered),
            None,
            vec![ended_early.to_owned()],
        ),
        (
            "tried with something to fix, and nobody answered either",
            Some(&unanswered_and_failed),
            None,
            vec![
                "The last try did not work: A real run would stop at step 1. It is too late. Fix \
                 that and try again."
                    .to_owned(),
            ],
        ),
        (
            "changed since the try",
            Some(&of_another),
            None,
            try_first.clone(),
        ),
        (
            "already on, or turned on before, and unchanged",
            None,
            Some(hash),
            none.clone(),
        ),
        (
            "changed since it was turned on, and not tried since",
            None,
            Some(other),
            try_first,
        ),
        (
            "changed since it was turned on, tried since and worked",
            Some(&worked),
            Some(other),
            none,
        ),
    ];
    for (case, tried, in_use, expected) in table {
        for seen in [None, Some(hash)] {
            assert_eq!(
                blockers_with(&working, 0, seen, tried, in_use),
                expected,
                "{case}"
            );
        }
    }

    // Where Sovra has nothing to try a workflow with, the same workflow says
    // so, and never that a try failed or that a button would help. One that
    // needs no try is not held up by it.
    let report = check(&working, &builtin_actions());
    let without = |tried: Option<&Tried>, in_use: Option<DefinitionHash>| {
        texts(turn_on_blockers(&TurnOnFacts {
            report: &report,
            proposals_waiting: 0,
            working: hash,
            seen: None,
            tried,
            in_use,
            can_try: false,
        }))
    };
    assert_eq!(without(None, None), [CANNOT_TRY]);
    assert_eq!(without(Some(&of_another), Some(other)), [CANNOT_TRY]);
    // Not even when one did fail, in a Sovra that could try: "try again"
    // would be no help here.
    assert_eq!(without(Some(&failed), None), [CANNOT_TRY]);
    assert_eq!(without(None, Some(hash)), Vec::<String>::new());
    assert_eq!(without(Some(&worked), None), Vec::<String>::new());

    // A workflow that is not ready is told what to fix, and not to try it:
    // it cannot be tried either.
    let empty = Definition::draft(WorkflowId::from("w"), "Nothing yet");
    let not_ready = blockers_with(&empty, 0, None, None, None);
    assert_ne!(not_ready, Vec::<String>::new());
    assert!(
        !not_ready.contains(&TRY_IT_FIRST.to_owned()),
        "{not_ready:?}"
    );
}

#[test]
fn a_try_is_kept_only_for_the_workflow_as_it_was_tried() {
    let working = says_hello();
    let hash = working.hash();
    let mut record = DeskRecord::default();
    assert!(view_of(&working, &record, &[]).tried.is_none());
    assert_eq!(
        view_of(&working, &record, &[]).turn_on_words(),
        [TRY_IT_FIRST]
    );

    let tried = Tried::new(
        hash,
        Timestamp(4),
        true,
        Some("not kept for a try that worked"),
    );
    assert_eq!(tried.problem, None);
    assert!(record.note_try(tried.clone()));
    assert!(!record.note_try(tried.clone()), "the same try is no news");
    let seen = view_of(&working, &record, &[]);
    assert_eq!(seen.tried, Some(tried.clone()));
    assert_eq!(seen.turn_on_words(), Vec::<String>::new());

    // It survives being written down and read back.
    let read = DeskRecord::from_json(&serde_json::to_string(&record).unwrap()).unwrap();
    assert_eq!(read.tried, Some(tried));

    // The same workflow keeps its try. A changed one loses it, and going
    // back to what was tried does not bring it back.
    assert!(!record.keep_try_only_of(hash));
    let mut changed = working.clone();
    changed.title = "Changed".into();
    assert!(record.keep_try_only_of(changed.hash()));
    assert_eq!(record.tried, None);
    assert!(!record.keep_try_only_of(hash));
    assert_eq!(
        view_of(&working, &record, &[]).turn_on_words(),
        [TRY_IT_FIRST]
    );

    // A try on record of another workflow is not shown as this one's, even
    // before anything took it away.
    record.note_try(Tried::new(changed.hash(), Timestamp(5), true, None));
    let seen = view_of(&working, &record, &[]);
    assert_eq!(seen.tried, None);
    assert_eq!(seen.turn_on_words(), [TRY_IT_FIRST]);

    // One that ended early keeps what was said of it, and the workflow is
    // still one to try.
    let early = Tried::of(
        &TrialResult {
            definition: hash,
            worked: false,
            ended_early: Some(EndedEarly {
                why: WhyEarly::SaidNo,
                words: "The try ended early, because you said no.".to_owned(),
            }),
            problems: Vec::new(),
        },
        Timestamp(6),
    );
    assert!(record.note_try(early.clone()));
    let read = DeskRecord::from_json(&serde_json::to_string(&record).unwrap()).unwrap();
    assert_eq!(read.tried, Some(early));
    let seen = view_of(&working, &read, &[]);
    assert_eq!(seen.next, Some(NextStep::Try));
    assert_eq!(seen.tried.map(|tried| tried.end()), Some(TryEnd::SaidNo));
    assert_eq!(seen.turn_on_blockers[0].kind, StaysOff::TryEndedEarly);

    // A long problem is cut to what is kept.
    let long = Tried::new(hash, Timestamp(6), false, Some(&"x".repeat(5_000)));
    assert_eq!(
        long.problem.map(|problem| problem.chars().count()),
        Some(MAX_TRY_PROBLEM_CHARS)
    );
}

#[test]
fn each_reason_a_workflow_stays_off_has_a_kind_and_the_kinds_say_what_comes_next() {
    let working = says_hello();
    let hash = working.hash();
    let report = check(&working, &builtin_actions());
    let facts = TurnOnFacts {
        report: &report,
        proposals_waiting: 0,
        working: hash,
        seen: Some(hash),
        tried: None,
        in_use: None,
        can_try: true,
    };
    let kinds = |facts: &TurnOnFacts<'_>| -> Vec<StaysOff> {
        turn_on_blockers(facts)
            .into_iter()
            .map(|reason| reason.kind)
            .collect()
    };
    let next = |facts: &TurnOnFacts<'_>| NextStep::after(&turn_on_blockers(facts));
    let failed = Tried::new(hash, Timestamp(1), false, Some("It broke."));
    let worked = Tried::new(hash, Timestamp(1), true, None);

    assert_eq!(kinds(&facts), [StaysOff::NotTried]);
    assert_eq!(next(&facts), Some(NextStep::Try));
    let tried = TurnOnFacts {
        tried: Some(&failed),
        ..facts
    };
    assert_eq!(kinds(&tried), [StaysOff::TryFailed]);
    assert_eq!(next(&tried), Some(NextStep::Try));
    let cannot = TurnOnFacts {
        can_try: false,
        ..facts
    };
    assert_eq!(kinds(&cannot), [StaysOff::CannotTry]);

    // Nothing is left, so it can be turned on. A suggestion that waits stops
    // that, and is a mark of its own: no other next step is named.
    let ready = TurnOnFacts {
        tried: Some(&worked),
        ..facts
    };
    assert_eq!(kinds(&ready), []);
    assert_eq!(next(&ready), Some(NextStep::TurnOn));
    let waiting = TurnOnFacts {
        proposals_waiting: 2,
        ..ready
    };
    assert_eq!(kinds(&waiting), [StaysOff::SuggestionWaiting]);
    assert_eq!(next(&waiting), None);
    // Trying it can still be done beside the suggestion.
    let to_try = TurnOnFacts {
        proposals_waiting: 1,
        ..facts
    };
    assert_eq!(
        kinds(&to_try),
        [StaysOff::NotTried, StaysOff::SuggestionWaiting]
    );
    assert_eq!(next(&to_try), Some(NextStep::Try));
    let other = Definition::draft(WorkflowId::from("w"), "Another").hash();
    let looked_at_another = TurnOnFacts {
        seen: Some(other),
        ..ready
    };
    assert_eq!(kinds(&looked_at_another), [StaysOff::Changed]);
    assert_eq!(next(&looked_at_another), None);

    // What is to fix names what was found, and the step and the field it is
    // about, so a button can lead there. Past a few, the rest is one reason
    // more.
    let blanks: Vec<Step> = (0..BLOCKERS_SHOWN + 2)
        .map(|index| {
            Step::Do(DoStep {
                id: StepId::from(format!("s{index}").as_str()),
                action: ActionName::from("chat.say"),
                connection: None,
                inputs: [(
                    "text".to_owned(),
                    Input::Blank {
                        ask: "What shall it say?".into(),
                    },
                )]
                .into(),
            })
        })
        .collect();
    let unfinished = Definition {
        steps: blanks,
        ..working
    };
    let report = check(&unfinished, &builtin_actions());
    let unfinished = TurnOnFacts {
        report: &report,
        working: unfinished.hash(),
        seen: None,
        ..facts
    };
    let found = kinds(&unfinished);
    assert_eq!(
        found[0],
        StaysOff::ToFix {
            finding: FindingKind::Blank,
            step: Some(StepId::from("s0")),
            input: Some("text".to_owned()),
        }
    );
    assert_eq!(found.last(), Some(&StaysOff::MoreToFix));
    assert_eq!(found.len(), BLOCKERS_SHOWN + 1);
    assert_eq!(next(&unfinished), Some(NextStep::Finish));
    let unfinished = TurnOnFacts {
        proposals_waiting: 1,
        ..unfinished
    };
    assert_eq!(next(&unfinished), Some(NextStep::Finish));

    // The words are the same everywhere a workflow is listed.
    assert_eq!(
        [NextStep::Finish, NextStep::Try, NextStep::TurnOn].map(NextStep::words),
        ["Not ready yet", "Ready to try", "Ready to turn on"]
    );
}

#[test]
fn a_workflow_that_anything_keeps_off_is_never_called_ready_to_turn_on() {
    let every = [
        StaysOff::Changed,
        StaysOff::ToFix {
            finding: FindingKind::Blank,
            step: None,
            input: None,
        },
        StaysOff::MoreToFix,
        StaysOff::NotTried,
        StaysOff::TryFailed,
        StaysOff::TryEndedEarly,
        StaysOff::CannotTry,
        StaysOff::SuggestionWaiting,
    ];
    // A kind added later has to be put in the list above.
    for kind in &every {
        match kind {
            StaysOff::Changed
            | StaysOff::ToFix { .. }
            | StaysOff::MoreToFix
            | StaysOff::NotTried
            | StaysOff::TryFailed
            | StaysOff::TryEndedEarly
            | StaysOff::CannotTry
            | StaysOff::SuggestionWaiting => {}
        }
    }
    // Every way these can come together, and only none of them is ready.
    for together in 0..1_u32 << every.len() {
        let reasons: Vec<TurnOnReason> = every
            .iter()
            .enumerate()
            .filter(|(index, _)| together & (1 << index) != 0)
            .map(|(_, kind)| TurnOnReason::new(kind.clone(), "Something keeps it off."))
            .collect();
        assert_eq!(
            NextStep::after(&reasons) == Some(NextStep::TurnOn),
            reasons.is_empty(),
            "{reasons:?}"
        );
    }
}

#[test]
fn a_workflow_that_is_on_as_it_is_has_nothing_left_to_do_and_a_changed_one_has() {
    let working = says_hello();
    let mut record = DeskRecord::default();
    record.turn_on(working.hash(), 0, PersonAt::ThisComputer, Timestamp(1));
    let versions = [kept(&working, 1)];
    let on = view_of(&working, &record, &versions);
    assert_eq!((on.next, NextStep::of(&on)), (None, None));
    let mut changed = working.clone();
    changed.title = "Changed".into();
    let seen = view_of(&changed, &record, &versions);
    assert!(seen.on && seen.changes_not_in_use);
    assert_eq!(seen.next, Some(NextStep::Try));
    // Turned off as it was, it can be turned on again as it is.
    record.turn_off(PersonAt::ThisComputer, Timestamp(2));
    let off = view_of(&working, &record, &versions);
    assert_eq!(off.next, Some(NextStep::TurnOn));
}

#[test]
fn of_two_tries_of_one_workflow_the_one_that_worked_counts_whichever_is_heard_first() {
    let working = says_hello();
    let hash = working.hash();
    let try_at = |at: i64, worked: bool| Tried::new(hash, Timestamp(at), worked, Some("It broke."));
    // Two tries, in the order the desk hears of them, and the one it keeps.
    // They may go at once, so the one that ended first may be heard last.
    let table = [
        (try_at(1, true), try_at(2, false), try_at(1, true)),
        (try_at(2, true), try_at(1, false), try_at(2, true)),
        (try_at(1, false), try_at(2, true), try_at(2, true)),
        (try_at(2, false), try_at(1, true), try_at(1, true)),
        (try_at(1, false), try_at(2, false), try_at(2, false)),
        (try_at(2, false), try_at(1, false), try_at(2, false)),
        (try_at(1, true), try_at(2, true), try_at(2, true)),
        (try_at(2, true), try_at(1, true), try_at(2, true)),
    ];
    for (first, second, kept) in table {
        let mut record = DeskRecord::default();
        assert!(record.note_try(first.clone()));
        let news = record.note_try(second.clone());
        assert_eq!(record.tried.as_ref(), Some(&kept), "{first:?}, {second:?}");
        assert_eq!(news, kept == second, "{first:?}, {second:?}");
    }

    // A try of another workflow says nothing about this one, so it does not
    // hold its place.
    let mut record = DeskRecord::default();
    let mut other = working;
    other.title = "Another workflow".into();
    record.note_try(Tried::new(other.hash(), Timestamp(9), true, None));
    assert!(record.note_try(try_at(1, false)));
    assert_eq!(record.tried, Some(try_at(1, false)));
}

#[test]
fn a_try_that_ended_is_news_about_the_workflow_and_opens_nothing() {
    let mut state = DeskState::default();
    let mine = seen_as("mine", "My own");
    state.apply(&DeskEvent::Opened { view: mine.clone() });
    state.apply(&refused(Some("mine")));

    // A try of another workflow ended: its row is brought up to date.
    state.apply(&DeskEvent::Tried {
        view: seen_as("other", "Another"),
    });
    assert_eq!(state.open, Some(mine.clone()));
    assert!(state.row(&WorkflowId::from("other")).is_some());
    assert!(state.open_refusal().is_some(), "a refusal still stands");

    // A try of the open workflow ended: what is open is the new view.
    let mut tried = mine;
    tried.tried = Some(Tried::new(tried.hash, Timestamp(3), true, None));
    tried.turn_on_blockers.clear();
    state.apply(&DeskEvent::Tried {
        view: tried.clone(),
    });
    assert_eq!(state.open, Some(tried.clone()));

    // So it is when an app the workflow uses has changed.
    state.apply(&DeskEvent::CheckedAgain {
        view: seen_as("third", "A third"),
    });
    assert!(state.row(&WorkflowId::from("third")).is_some());
    let mut checked = tried;
    checked.tried = None;
    state.apply(&DeskEvent::CheckedAgain {
        view: checked.clone(),
    });
    assert_eq!(state.open, Some(checked));
}

#[test]
fn a_finished_workflow_the_person_is_looking_at_may_be_turned_on() {
    let working = says_hello();
    assert_eq!(blockers(&working, 0, None), Vec::<String>::new());
    assert_eq!(
        blockers(&working, 0, Some(working.hash())),
        Vec::<String>::new()
    );
}

#[test]
fn an_unfinished_workflow_may_not_be_turned_on_and_says_why() {
    let draft = Definition::draft(id(), "Nothing yet");
    let report = check(&draft, &builtin_actions());
    assert!(
        report
            .errors()
            .any(|finding| finding.kind == FindingKind::NoSteps)
    );
    let found = blockers(&draft, 0, None);
    assert_eq!(found.len(), report.errors().count());
    assert_eq!(found[0], report.errors().next().unwrap().message);
}

#[test]
fn a_waiting_suggestion_stops_turning_on() {
    let working = says_hello();
    assert_eq!(
        blockers(&working, 1, None),
        [
            "A suggestion from Sovra's helper is waiting for your answer. Accept or decline it \
          first."
        ]
    );
    assert_eq!(
        blockers(&working, 2, None),
        [
            "2 suggestions from Sovra's helper are waiting for your answer. Accept or decline \
          them first."
        ]
    );
}

#[test]
fn a_workflow_that_changed_since_it_was_looked_at_is_not_turned_on() {
    let seen = says_hello();
    let now = apply_edits(&seen, &[add(1, notify("tell"))], &builtin_actions())
        .unwrap()
        .definition;
    assert_eq!(
        blockers(&now, 0, Some(seen.hash())),
        [
            "This workflow has changed since you last looked at it. Look at it again, then turn \
          it on."
        ]
    );
}

#[test]
fn a_long_list_of_things_to_fix_is_cut_short_and_counted() {
    let mut working = Definition::draft(id(), "Many blanks");
    for index in 0..8 {
        working
            .steps
            .push(act(&format!("say-{index}"), "chat.say", &[]));
    }
    let report = check(&working, &builtin_actions());
    let errors = report.errors().count();
    assert!(errors > BLOCKERS_SHOWN, "{errors} errors");
    let found = blockers(&working, 0, None);
    assert_eq!(found.len(), BLOCKERS_SHOWN + 1);
    assert_eq!(
        found.last().unwrap(),
        &format!("There are {} more things to fix.", errors - BLOCKERS_SHOWN)
    );
}

/// One step whose every field holds a character that does not show, and after
/// it one that is missing something.
fn one_fault_many_times() -> Definition {
    let mut working = Definition::draft(id(), "Hidden");
    let words = ["a", "b", "c", "d", "e", "f", "g", "h", "i", "j", "k", "l"];
    let hidden: Vec<(String, &str)> = words
        .iter()
        .flat_map(|name| {
            [
                (format!("{name}1"), "x\u{200B}"),
                (format!("{name}2"), "y\u{200B}"),
            ]
        })
        .collect();
    let hidden: Vec<(&str, &str)> = hidden
        .iter()
        .map(|(name, text)| (name.as_str(), *text))
        .collect();
    working.steps = vec![
        act("first", "no.such.action", &hidden),
        act("second", "chat.say", &[]),
    ];
    working
}

#[test]
fn one_fault_in_many_fields_hides_no_other_kind_of_fault() {
    let working = one_fault_many_times();
    let report = check(&working, &builtin_actions());
    let missing = report
        .errors()
        .find(|finding| finding.step == Some(StepId::from("second")))
        .expect("the second step has no text");
    assert!(report.errors().count() > 20);
    let found = blockers(&working, 0, None);
    assert_eq!(found.len(), BLOCKERS_SHOWN + 1);
    assert!(found.contains(&missing.message), "{found:#?}");
}

#[test]
fn one_fault_in_many_fields_hides_no_other_from_a_try() {
    let working = one_fault_many_times();
    let report = check(&working, &builtin_actions());
    let not_tried = crate::workflow_runs::may_try_now(working.hash(), working.hash(), &report, &[])
        .expect_err("it is not ready");
    let missing = "Step 2 is missing its";
    assert!(
        not_tried
            .to_fix
            .iter()
            .any(|says| says.starts_with(missing)),
        "{:#?}",
        not_tried.to_fix
    );
}

// ---------------------------------------------------------------------------
// The record
// ---------------------------------------------------------------------------

#[test]
fn a_new_record_is_off_and_nobody_has_changed_anything() {
    let record = DeskRecord::default();
    assert!(!record.on);
    assert_eq!(record.in_use, None);
    assert_eq!(record.since_version, Authors::default());
    assert_eq!(record.since_version.words(), "nobody");
}

#[test]
fn who_changed_a_workflow_is_news_once_for_each() {
    let mut record = DeskRecord::default();
    assert!(record.note_change(Proposer::Helper, &PersonAt::ThisComputer));
    assert!(!record.note_change(Proposer::Helper, &PersonAt::ThisComputer));
    assert_eq!(record.since_version.words(), "Sovra's helper");
    assert!(record.note_change(Proposer::Person, &PersonAt::ThisComputer));
    assert!(!record.note_change(Proposer::Person, &PersonAt::ThisComputer));
    assert_eq!(record.since_version.words(), "you and Sovra's helper");
}

#[test]
fn the_phones_a_workflow_was_changed_from_are_kept_with_the_version() {
    let phone = |device: &str| PersonAt::Phone {
        device: device.to_owned(),
    };
    let mut record = DeskRecord::default();
    assert!(!serde_json::to_string(&record).unwrap().contains("phones"));
    record.note_change(Proposer::Person, &PersonAt::ThisComputer);
    // The phone is news although the person has changed it already, once.
    assert!(record.note_change(Proposer::Person, &phone("Kitchen phone")));
    assert!(!record.note_change(Proposer::Person, &phone("Kitchen phone")));
    // A name is tidied like the names in the runs, and only a few are kept.
    assert!(record.note_change(Proposer::Helper, &phone("Work\nphone")));
    for index in 0..10 {
        record.note_change(Proposer::Person, &phone(&format!("Phone {index}")));
    }
    assert_eq!(record.phones_since_version.len(), MAX_PHONES_NAMED);
    assert_eq!(record.phones_since_version[0], "Kitchen phone");
    assert!(!record.phones_since_version[1].contains('\n'));

    let working = says_hello();
    record.note_version(0, Timestamp(5), working.hash(), Vec::new(), KeptWhy::Asked);
    assert_eq!(record.phones_since_version, Vec::<String>::new());
    let record = DeskRecord::from_json(&serde_json::to_string(&record).unwrap()).unwrap();
    let row = &view_of(&working, &record, &[kept(&working, 5)]).versions[0];
    assert_eq!(row.phones.len(), MAX_PHONES_NAMED);
    assert_eq!(row.phones[0], "Kitchen phone");
}

#[test]
fn a_kept_version_records_who_changed_it_and_what_it_widened_and_starts_afresh() {
    let mut record = DeskRecord::default();
    record.note_change(Proposer::Helper, &PersonAt::ThisComputer);
    let working = says_hello();
    let widened = widened_words(
        &Definition::draft(id(), "Say hello"),
        &working,
        &builtin_actions(),
    );
    assert!(!widened.is_empty(), "a first step is new");
    record.note_version(
        0,
        Timestamp(9),
        working.hash(),
        widened.clone(),
        KeptWhy::Asked,
    );
    assert_eq!(record.since_version, Authors::default());
    let note = record.note_for(0, Timestamp(9)).unwrap();
    assert_eq!(note.by.words(), "Sovra's helper");
    assert_eq!(note.widened, widened);
    assert_eq!(note.hash, working.hash());
    // A note is only for the version kept at that moment.
    assert_eq!(record.note_for(0, Timestamp(10)), None);
    assert_eq!(record.note_for(1, Timestamp(9)), None);
}

#[test]
fn turning_off_keeps_which_version_was_last_in_use() {
    let mut record = DeskRecord::default();
    let hash = says_hello().hash();
    record.turn_on(
        hash,
        2,
        PersonAt::Phone {
            device: "Pixel".into(),
        },
        Timestamp(40),
    );
    assert!(record.on);
    record.turn_off(PersonAt::ThisComputer, Timestamp(20));
    assert!(!record.on);
    let in_use = record.in_use.unwrap();
    assert_eq!(
        (in_use.hash, in_use.version, in_use.at),
        (hash, 2, Timestamp(40))
    );
}

#[test]
fn suggestions_get_names_that_are_never_used_twice() {
    let mut record = DeskRecord::default();
    let first = record.add_proposal(vec![Edit::Tidy], Timestamp(1));
    let second = record.add_proposal(vec![rename("Other")], Timestamp(2));
    assert_ne!(first, second);
    assert_eq!(record.take_proposal(first).unwrap().edits, [Edit::Tidy]);
    assert_eq!(record.take_proposal(first), None);
    let third = record.add_proposal(vec![Edit::Tidy], Timestamp(3));
    assert!(third != first && third != second);
    assert_eq!(record.proposals.len(), 2);
}

#[test]
fn a_record_is_saved_and_read_back_whole() {
    let mut record = DeskRecord::default();
    let working = says_hello();
    record.note_change(Proposer::Person, &PersonAt::ThisComputer);
    record.note_version(
        0,
        Timestamp(9),
        working.hash(),
        vec!["More".into()],
        KeptWhy::TurnedOn,
    );
    record.turn_on(working.hash(), 0, PersonAt::ThisComputer, Timestamp(9));
    record.note_change(Proposer::Helper, &PersonAt::ThisComputer);
    record.add_proposal(vec![add(1, notify("tell"))], Timestamp(12));
    record.revision = 4;
    let row = record.row(&id()).unwrap();
    assert_eq!(row.kind, DESK_RECORD);
    assert_eq!(row.id, "art-1-0");
    assert_eq!(row.revision, 4);
    assert_eq!(row.summary_json, "{\"on\":true}");
    assert_eq!(DeskRecord::from_json(&row.record_json).unwrap(), record);
}

#[test]
fn a_record_from_a_later_sovra_still_says_whether_the_workflow_is_on() {
    let record =
        DeskRecord::from_json(r#"{"revision":3,"on":true,"something_new":{"a":1}}"#).unwrap();
    assert!(record.on);
    assert_eq!(record.revision, 3);
    // And one from before a part existed reads as that part being empty.
    assert_eq!(DeskRecord::from_json("{}").unwrap(), DeskRecord::default());
}

#[test]
fn a_saved_workflow_reads_back_the_same_with_the_same_hash() {
    let mut working = says_hello();
    working
        .editor
        .places
        .insert(StepId::from("hello"), Place { x: 2, y: -1 });
    working
        .editor
        .labels
        .insert(StepId::from("hello"), "Greet".into());
    let text = saved_text(&working).unwrap();
    assert!(text.contains('\n'), "set out in lines, to read as source");
    let back = Definition::from_json(&text).unwrap();
    assert_eq!(back, working);
    assert_eq!(back.hash(), working.hash());
}

#[test]
fn a_workflow_near_the_largest_size_is_saved_in_a_form_that_still_reads_back() {
    use crate::workflows::MAX_DEFINITION_BYTES;
    let mut working = says_hello();
    let room = MAX_DEFINITION_BYTES - serde_json::to_string(&working).unwrap().len();
    // A note that fills the workflow to just under the largest size. The
    // name and quotes around it take a few bytes of that room.
    working
        .editor
        .notes
        .insert(StepId::from("hello"), "n".repeat(room - 64));
    assert!(serde_json::to_string(&working).unwrap().len() <= MAX_DEFINITION_BYTES);
    assert!(serde_json::to_string_pretty(&working).unwrap().len() > MAX_DEFINITION_BYTES);
    let text = saved_text(&working).unwrap();
    assert!(text.len() <= MAX_DEFINITION_BYTES);
    assert_eq!(Definition::from_json(&text).unwrap(), working);
}

// ---------------------------------------------------------------------------
// What a screen reads
// ---------------------------------------------------------------------------

#[test]
fn a_workflow_that_was_never_on_has_nothing_in_use_and_nothing_to_compare() {
    let working = says_hello();
    let seen = view_of(&working, &DeskRecord::default(), &[]);
    assert!(!seen.on);
    assert!(!seen.changes_not_in_use);
    assert_eq!(seen.widened_since_on, []);
    // It is finished, and has not been tried yet.
    assert_eq!(seen.turn_on_words(), [TRY_IT_FIRST]);
    assert_eq!(seen.hash, working.hash());
    assert_eq!(seen.sentences.len(), 2, "when it starts, and its one step");
    assert_eq!(
        seen.card.text(),
        can_do_card(&working, &builtin_actions(), &LocalZone::utc()).text()
    );
    let row = WorkflowRow::of(&seen);
    assert_eq!(row.next, Some(NextStep::Try));
    assert!(!row.on && !row.changes_not_in_use && !row.proposal_waiting);

    // Once a try of it as it is has worked, it could be turned on.
    let mut record = DeskRecord::default();
    record.note_try(Tried::new(working.hash(), Timestamp(3), true, None));
    let seen = view_of(&working, &record, &[]);
    assert_eq!(seen.turn_on_words(), Vec::<String>::new());
    assert_eq!(WorkflowRow::of(&seen).next, Some(NextStep::TurnOn));
}

#[test]
fn changes_made_after_turning_on_are_not_in_use_and_say_what_they_widen() {
    let catalogue = builtin_actions();
    let turned_on = says_hello();
    let versions = [kept(&turned_on, 20)];
    let mut record = DeskRecord::default();
    record.note_version(
        0,
        Timestamp(20),
        turned_on.hash(),
        Vec::new(),
        KeptWhy::TurnedOn,
    );
    record.turn_on(turned_on.hash(), 0, PersonAt::ThisComputer, Timestamp(20));

    let same = view_of(&turned_on, &record, &versions);
    assert!(same.on && !same.changes_not_in_use);
    assert_eq!(same.widened_since_on, []);
    assert_eq!(same.in_use_reads, None, "it is the version in use");
    assert!(same.versions[0].in_use);

    // Moving a box is not a change to what is in use.
    let mut moved = turned_on.clone();
    moved
        .editor
        .places
        .insert(StepId::from("hello"), Place { x: 1, y: 1 });
    assert!(!view_of(&moved, &record, &versions).changes_not_in_use);

    let wider = apply_edits(&turned_on, &[add(1, notify("tell"))], &catalogue)
        .unwrap()
        .definition;
    let changed = view_of(&wider, &record, &versions);
    assert!(changed.on && changed.changes_not_in_use);
    assert!(
        changed
            .widened_since_on
            .iter()
            .any(|widening| widening.kind == WideningKind::NewAction)
    );
    assert!(WorkflowRow::of(&changed).changes_not_in_use);
    // The version in use reads as it did when it was turned on.
    assert_eq!(
        changed.in_use_reads,
        Some(Ok(same.sentences.clone())),
        "what a screen puts beside the version here"
    );
    assert_ne!(changed.sentences, same.sentences);

    // A version in use that cannot be read is said, and never passed off as
    // one that can do no less than the version here.
    let lost = view_of(&wider, &record, &[]);
    assert_eq!(lost.widened_since_on, []);
    let Some(Err(why)) = lost.in_use_reads else {
        panic!("the version in use is gone");
    };
    assert!(why.contains("can no longer be found"), "{why}");

    // A change that widens nothing is still a change not in use.
    let renamed = apply_edits(&turned_on, &[rename("Greet")], &catalogue)
        .unwrap()
        .definition;
    let changed = view_of(&renamed, &record, &versions);
    assert!(changed.changes_not_in_use);
    assert_eq!(changed.widened_since_on, []);

    // Off: nothing is in use, and what changed since is still said.
    record.turn_off(PersonAt::ThisComputer, Timestamp(20));
    let off = view_of(&wider, &record, &versions);
    assert!(!off.on && !off.changes_not_in_use);
    assert_ne!(off.widened_since_on, Vec::new());
    assert!(!off.versions[0].in_use);
}

#[test]
fn the_versions_are_listed_newest_first_with_what_the_desk_noted() {
    let first = says_hello();
    let second = apply_edits(&first, &[add(1, notify("tell"))], &builtin_actions())
        .unwrap()
        .definition;
    let versions = [kept(&first, 10), kept(&second, 30), kept(&first, 50)];
    let mut record = DeskRecord::default();
    record.note_change(Proposer::Person, &PersonAt::ThisComputer);
    record.note_version(
        0,
        Timestamp(10),
        first.hash(),
        vec!["A".into()],
        KeptWhy::Asked,
    );
    record.note_change(Proposer::Helper, &PersonAt::ThisComputer);
    record.note_version(
        1,
        Timestamp(30),
        second.hash(),
        vec!["B".into()],
        KeptWhy::TurnedOn,
    );
    record.turn_on(second.hash(), 1, PersonAt::ThisComputer, Timestamp(30));
    // The third was kept, and its note never written.
    let seen = view_of(&second, &record, &versions);
    let rows: Vec<_> = seen
        .versions
        .iter()
        .map(|row| {
            (
                row.version,
                row.kept_at.0,
                row.proposed_by.map(Authors::words),
                row.why,
                row.widened.join(","),
                row.in_use,
            )
        })
        .collect();
    assert_eq!(
        rows,
        [
            (2, 50, None, None, String::new(), false),
            (
                1,
                30,
                Some("Sovra's helper"),
                Some(KeptWhy::TurnedOn),
                "B".to_owned(),
                true
            ),
            (
                0,
                10,
                Some("you"),
                Some(KeptWhy::Asked),
                "A".to_owned(),
                false
            ),
        ]
    );
    assert_eq!(seen.older_versions, 0);
}

#[test]
fn only_the_newest_versions_are_listed_and_the_rest_are_counted() {
    let working = says_hello();
    let versions: Vec<ArtifactVersion> = (0..VERSIONS_SHOWN + 7)
        .map(|index| kept(&working, i64::try_from(index).unwrap()))
        .collect();
    let seen = view_of(&working, &DeskRecord::default(), &versions);
    assert_eq!(seen.versions.len(), VERSIONS_SHOWN);
    assert_eq!(seen.older_versions, 7);
    assert_eq!(
        usize::try_from(seen.versions[0].version).unwrap(),
        VERSIONS_SHOWN + 6
    );
}

#[test]
fn a_waiting_suggestion_is_shown_with_what_it_widens_and_both_readings() {
    let working = says_hello();
    let mut record = DeskRecord::default();
    let proposal = record.add_proposal(vec![add(1, notify("tell"))], Timestamp(15));
    let seen = view_of(&working, &record, &[]);
    assert_eq!(seen.proposals.len(), 1);
    let shown = &seen.proposals[0];
    assert_eq!(shown.id, proposal);
    assert_eq!(shown.made_at, Timestamp(15));
    assert_ne!(shown.widens, Vec::new());
    assert_eq!(shown.before, seen.sentences, "nothing is changed yet");
    assert_eq!(shown.after.len(), shown.before.len() + 1);
    assert_eq!(seen.definition, working, "a suggestion changes nothing");
    assert!(
        !seen.turn_on_blockers.is_empty(),
        "it waits, so the workflow is not ready"
    );
    let row = WorkflowRow::of(&seen);
    assert!(row.proposal_waiting);
}

#[test]
fn a_suggestion_that_no_longer_fits_the_workflow_says_why() {
    let stored = StoredProposal {
        id: ProposalId(0),
        edits: vec![add(1, notify("hello"))],
        made_at: Timestamp(1),
    };
    let refusal = evaluate_proposal(
        &stored,
        &says_hello(),
        &builtin_actions(),
        &LocalZone::utc(),
    )
    .unwrap_err();
    assert_eq!(refusal.kind, RefusalKind::NameTaken);
}

// ---------------------------------------------------------------------------
// The list
// ---------------------------------------------------------------------------

fn row(id: &str, title: &str, created: i64) -> WorkflowRow {
    WorkflowRow {
        id: WorkflowId::from(id),
        title: title.to_owned(),
        shown_as: String::new(),
        on: false,
        steps: Some(2),
        changes_not_in_use: false,
        proposal_waiting: false,
        next: None,
        created_at: Timestamp(created),
        updated_at: Timestamp(created),
        problem: None,
        hash: None,
        when: None,
        put_to_use: false,
        glance: Vec::new(),
        waits_to_go_live: false,
    }
}

#[test]
fn workflows_with_one_title_are_told_apart_the_older_first() {
    let mut rows = vec![
        row("c", "Morning summary", 30),
        row("a", "File my invoices", 5),
        row("b", "Morning summary", 10),
        row("d", "morning summary", 1),
        row("e", "Morning summary", 20),
    ];
    order_rows(&mut rows);
    let shown: Vec<(&str, &str)> = rows
        .iter()
        .map(|row| (row.id.as_str(), row.shown_as.as_str()))
        .collect();
    assert_eq!(
        shown,
        [
            ("a", "File my invoices"),
            ("b", "Morning summary"),
            ("e", "Morning summary (2)"),
            ("c", "Morning summary (3)"),
            ("d", "morning summary"),
        ]
    );
    // Ordering again gives the same names.
    order_rows(&mut rows);
    assert_eq!(rows[3].shown_as, "Morning summary (3)");
}

// ---------------------------------------------------------------------------
// The state a screen folds
// ---------------------------------------------------------------------------

fn seen_as(id: &str, title: &str) -> Box<WorkflowView> {
    let draft = Definition::draft(WorkflowId::from(id), title);
    let working = apply_edits(&draft, &[add(0, say("hello", "Hello"))], &builtin_actions())
        .unwrap()
        .definition;
    Box::new(view_of(&working, &DeskRecord::default(), &[]))
}

fn refused(id: Option<&str>) -> DeskEvent {
    DeskEvent::Refused {
        id: id.map(WorkflowId::from),
        request_id: None,
        refusal: DeskRefusal::plain(Asked::Edit, Proposer::Person, "No.").with_fix("Try this."),
    }
}

fn changed(view: &WorkflowView) -> DeskEvent {
    DeskEvent::Changed {
        view: Box::new(view.clone()),
        change: ChangeKind::Edited,
        by: Proposer::Person,
        widened: Vec::new(),
    }
}

#[test]
fn the_list_arrives_and_is_ordered() {
    let mut state = DeskState::default();
    assert!(!state.loaded);
    state.apply(&DeskEvent::Listed {
        workflows: vec![row("b", "Tidy", 2), row("a", "Tidy", 1), row("c", "Ask", 3)],
    });
    assert!(state.loaded);
    let shown: Vec<&str> = state
        .workflows
        .iter()
        .map(|row| row.shown_as.as_str())
        .collect();
    assert_eq!(shown, ["Ask", "Tidy", "Tidy (2)"]);
    assert_eq!(
        state.row(&WorkflowId::from("b")).unwrap().shown_as,
        "Tidy (2)"
    );
}

#[test]
fn a_new_workflow_is_listed_opened_and_matched_to_its_request() {
    let mut state = DeskState::default();
    state.apply(&refused(None));
    state.apply(&DeskEvent::Failed {
        id: None,
        request_id: Some(3),
        kind: DeskFailure::NotDone,
        message: "Sovra could not save this workflow.".into(),
    });
    assert_eq!(
        state.notice.as_deref(),
        Some("Sovra could not save this workflow.")
    );
    let view = seen_as("a", "Morning summary");
    state.apply(&DeskEvent::Created {
        request_id: 4,
        by: Proposer::Person,
        view: view.clone(),
    });
    assert_eq!(state.created, Some((4, WorkflowId::from("a"))));
    assert_eq!(state.open, Some(view));
    assert_eq!(state.workflows.len(), 1);
    assert_eq!(state.refusal, None, "the refusal was about making one");
    assert_eq!(state.notice, None);
}

#[test]
fn a_helpers_request_always_carries_the_mark_and_a_count_from_zero_never_does() {
    for number in [0, 1, 4, u64::from(u32::MAX), HELPER_REQUEST_MARK | 9] {
        let sent = match (HelperRequest::CreateDraft {
            request_id: number,
            title: "Morning summary".into(),
            description: String::new(),
            chat: None,
        })
        .into_command()
        {
            DeskCommand::CreateDraft { request_id, .. } => request_id,
            other => panic!("a draft is asked for: {other:?}"),
        };
        assert!(is_helper_request(sent), "{number}");
        assert_eq!(sent, helper_request_id(number));
        assert_eq!(
            sent & !HELPER_REQUEST_MARK,
            number & !HELPER_REQUEST_MARK,
            "the asker's own number is still there to be read"
        );
    }
    // A screen counting its requests up from zero stays clear of the mark.
    for own in [0, 1, 4, u64::from(u32::MAX), HELPER_REQUEST_MARK - 1] {
        assert!(!is_helper_request(own), "{own}");
    }
}

#[test]
fn what_the_helper_made_or_was_refused_is_never_taken_for_the_persons() {
    let mut state = DeskState::default();
    // The person asked for a draft under number 4 and has one open meanwhile.
    let mine = seen_as("mine", "My own");
    state.apply(&DeskEvent::Opened { view: mine.clone() });

    // The helper's draft arrives, under the helper's number 4.
    let helpers = seen_as("helpers", "Built in chat");
    state.apply(&DeskEvent::Created {
        request_id: helper_request_id(4),
        by: Proposer::Helper,
        view: helpers.clone(),
    });
    assert_eq!(state.created, None, "it answers nothing the person asked");
    assert_eq!(state.open, Some(mine.clone()), "what is open stays open");
    assert!(
        state.row(&WorkflowId::from("helpers")).is_some(),
        "it is in the list"
    );

    // Neither half of the rule is enough for it to count as the person's:
    // not who made it, and not the number alone.
    state.apply(&DeskEvent::Created {
        request_id: 4,
        by: Proposer::Helper,
        view: helpers.clone(),
    });
    state.apply(&DeskEvent::Created {
        request_id: helper_request_id(4),
        by: Proposer::Person,
        view: helpers,
    });
    assert_eq!(state.created, None);
    assert_eq!(state.open, Some(mine));

    // A draft of the helper's that was refused, or could not be saved, is
    // the helper's to hear about.
    state.apply(&DeskEvent::Refused {
        id: None,
        request_id: Some(helper_request_id(5)),
        refusal: DeskRefusal::plain(Asked::Create, Proposer::Helper, "No."),
    });
    state.apply(&DeskEvent::Failed {
        id: None,
        request_id: Some(helper_request_id(6)),
        kind: DeskFailure::NotDone,
        message: "Sovra could not save this workflow.".into(),
    });
    assert_eq!(state.refusal, None);
    assert_eq!(state.notice, None);
    // So is a change of the helper's that was refused, to the workflow the
    // person has open and with no number on it at all.
    state.apply(&DeskEvent::Refused {
        id: Some(WorkflowId::from("mine")),
        request_id: None,
        refusal: DeskRefusal::plain(Asked::Edit, Proposer::Helper, "No."),
    });
    assert_eq!(state.refusal, None);
    assert_eq!(state.open_refusal(), None);
    // The person's own refused change to it is shown.
    state.apply(&refused(Some("mine")));
    assert!(state.open_refusal().is_some());
    state.refusal = None;

    // The person's own draft, under their number 4, is theirs.
    let made = seen_as("made", "Mine too");
    state.apply(&DeskEvent::Created {
        request_id: 4,
        by: Proposer::Person,
        view: made.clone(),
    });
    assert_eq!(state.created, Some((4, WorkflowId::from("made"))));
    assert_eq!(state.open, Some(made));
}

#[test]
fn a_change_updates_the_row_and_the_open_workflow_only_when_it_is_that_one() {
    let mut state = DeskState::default();
    let first = seen_as("a", "First");
    let second = seen_as("b", "Second");
    state.apply(&DeskEvent::Opened {
        view: first.clone(),
    });
    state.apply(&DeskEvent::Opened {
        view: second.clone(),
    });
    assert_eq!(state.open.as_ref().unwrap().id.as_str(), "b");
    assert_eq!(state.workflows.len(), 2);

    // The helper changes the other workflow while this one is open.
    let mut first_renamed = (*first).clone();
    first_renamed.definition.title = "First, renamed".into();
    state.apply(&changed(&first_renamed));
    assert_eq!(state.open.as_ref().unwrap().id.as_str(), "b");
    assert_eq!(
        state.row(&WorkflowId::from("a")).unwrap().title,
        "First, renamed"
    );

    let mut second_on = (*second).clone();
    second_on.on = true;
    state.apply(&DeskEvent::TurnedOn {
        view: Box::new(second_on),
    });
    assert!(state.open.as_ref().unwrap().on);
    assert!(state.row(&WorkflowId::from("b")).unwrap().on);

    state.close();
    assert_eq!(state.open, None);
    assert_eq!(state.workflows.len(), 2, "closing forgets nothing else");
}

#[test]
fn the_last_refusal_stays_until_that_workflow_is_changed() {
    let mut state = DeskState::default();
    let open = seen_as("a", "Open");
    let other = seen_as("b", "Other");
    state.apply(&DeskEvent::Opened { view: open.clone() });
    assert_eq!(state.open_refusal(), None);
    state.apply(&refused(Some("a")));
    assert_eq!(state.open_refusal().unwrap().words(), "No. Try this.");

    // A suggestion that waits and a change to another workflow leave it.
    state.apply(&DeskEvent::ProposalWaiting {
        view: open.clone(),
        proposal: ProposalId(0),
    });
    state.apply(&changed(&other));
    assert!(state.open_refusal().is_some());

    state.apply(&changed(&open));
    assert_eq!(state.open_refusal(), None);

    // A refusal about another workflow is not shown on this one.
    state.apply(&refused(Some("b")));
    assert_eq!(state.open_refusal(), None);
    assert!(state.refusal.is_some());
}

#[test]
fn a_deleted_workflow_leaves_the_list_and_closes() {
    let mut state = DeskState::default();
    let view = seen_as("a", "Gone soon");
    state.apply(&DeskEvent::Opened { view });
    state.apply(&DeskEvent::Opened {
        view: seen_as("b", "Stays"),
    });
    state.apply(&DeskEvent::Deleted {
        id: WorkflowId::from("b"),
    });
    assert_eq!(state.open, None);
    assert_eq!(state.workflows.len(), 1);
    assert_eq!(state.workflows[0].id.as_str(), "a");
}

#[test]
fn a_list_without_the_open_workflow_closes_it() {
    let mut state = DeskState::default();
    state.apply(&DeskEvent::Opened {
        view: seen_as("a", "Open"),
    });
    state.apply(&DeskEvent::Listed {
        workflows: vec![row("b", "Another", 1)],
    });
    assert_eq!(state.open, None);
}

#[test]
fn the_list_never_grows_past_what_one_person_keeps() {
    let mut state = DeskState::default();
    let rows: Vec<WorkflowRow> = (0..MAX_WORKFLOWS + 5)
        .map(|index| row(&format!("w{index}"), "Same", i64::try_from(index).unwrap()))
        .collect();
    state.apply(&DeskEvent::Listed { workflows: rows });
    assert_eq!(state.workflows.len(), MAX_WORKFLOWS);
    state.apply(&DeskEvent::Opened {
        view: seen_as("one-more", "One more"),
    });
    assert_eq!(state.workflows.len(), MAX_WORKFLOWS);
    assert!(state.open.is_some(), "it is still shown when opened");
}

#[test]
fn the_workspace_folds_desk_events() {
    let mut workspace = crate::WorkspaceState::new(1);
    assert!(!workspace.workflow_desk.loaded);
    workspace.apply_event(&crate::Event::WorkflowDesk(DeskEvent::Opened {
        view: seen_as("a", "Open"),
    }));
    assert_eq!(workspace.workflow_desk.workflows.len(), 1);
    assert_eq!(
        workspace
            .workflow_desk
            .open
            .as_ref()
            .unwrap()
            .definition
            .title,
        "Open"
    );
}

#[test]
fn the_helper_is_never_called_by_a_technical_name() {
    let mut words = vec![
        Authors {
            person: true,
            helper: true,
        }
        .words()
        .to_owned(),
        DeskRefusal::plain(Asked::TurnOn, Proposer::Person, "No.").words(),
    ];
    words.extend(blockers(
        &says_hello(),
        3,
        Some(Definition::draft(id(), "x").hash()),
    ));
    if let Decision::Refuse(refusal) = decide(
        &says_hello(),
        &[add(1, notify("tell"))],
        Proposer::Helper,
        Used::HasBeen,
        MAX_PROPOSALS,
        &builtin_actions(),
    ) {
        words.push(refusal.words());
    }
    for line in words {
        let lower = line.to_lowercase();
        for banned in [
            "agent", "persona", "node", "payload", "saga", "dag ", "proposal",
        ] {
            assert!(!lower.contains(banned), "{line:?} says {banned:?}");
        }
    }
}

#[test]
fn a_limit_that_goes_up_is_a_widening_the_helper_cannot_make_alone_once_it_was_on() {
    let working = says_hello();
    let mut limits = Limits::starter();
    limits.runs_per_day += 1;
    let decision = decide(
        &working,
        &[Edit::SetLimits { limits }],
        Proposer::Helper,
        Used::HasBeen,
        0,
        &builtin_actions(),
    );
    assert!(matches!(decision, Decision::Wait(_)), "{decision:?}");
}

// ---------------------------------------------------------------------------
// Asking from inside Sovra, and the version in use
// ---------------------------------------------------------------------------

#[test]
fn the_helper_is_told_what_the_event_says() {
    let view = seen_as("a", "Asked about");
    let refusal = DeskRefusal::plain(Asked::Edit, Proposer::Helper, "No.").with_fix("Try this.");
    assert_eq!(
        HelperAnswer::from_event(DeskEvent::Listed {
            workflows: vec![row("a", "One", 1)]
        }),
        HelperAnswer::Listed {
            workflows: vec![row("a", "One", 1)]
        }
    );
    assert_eq!(
        HelperAnswer::from_event(DeskEvent::Opened { view: view.clone() }),
        HelperAnswer::Opened { view: view.clone() }
    );
    assert_eq!(
        HelperAnswer::from_event(DeskEvent::Created {
            request_id: 3,
            by: Proposer::Helper,
            view: view.clone()
        }),
        HelperAnswer::Created { view: view.clone() }
    );
    assert_eq!(
        HelperAnswer::from_event(changed(&view)),
        HelperAnswer::Changed {
            view: view.clone(),
            widened: Vec::new()
        }
    );
    assert_eq!(
        HelperAnswer::from_event(DeskEvent::ProposalWaiting {
            view: view.clone(),
            proposal: ProposalId(4)
        }),
        HelperAnswer::WaitingForPerson {
            view: view.clone(),
            proposal: ProposalId(4)
        }
    );
    assert_eq!(
        HelperAnswer::from_event(DeskEvent::Refused {
            id: None,
            request_id: None,
            refusal: refusal.clone()
        }),
        HelperAnswer::Refused(refusal)
    );
    assert_eq!(
        HelperAnswer::from_event(DeskEvent::Failed {
            id: None,
            request_id: None,
            kind: DeskFailure::Gone,
            message: "Sovra could not save this change.".into()
        }),
        HelperAnswer::Failed {
            kind: DeskFailure::Gone,
            message: "Sovra could not save this change.".into()
        }
    );
    // Nothing a helper may ask ends in one of these, and if one arrived it
    // would not be passed off as the helper's doing.
    for event in [
        DeskEvent::TurnedOn { view: view.clone() },
        DeskEvent::TurnedOff { view: view.clone() },
        DeskEvent::Deleted {
            id: WorkflowId::from("a"),
        },
        DeskEvent::ProposalSettled {
            view,
            proposal: ProposalId(1),
            outcome: Settled::Accepted,
        },
    ] {
        assert!(matches!(
            HelperAnswer::from_event(event),
            HelperAnswer::Failed { .. }
        ));
    }
}

#[test]
fn the_version_in_use_is_the_one_that_was_turned_on_and_never_the_working_copy() {
    let turned_on = says_hello();
    let mut record = DeskRecord::default();
    assert_eq!(version_in_use(&id(), &record, &[]), Ok(None), "never on");

    let versions = [kept(&turned_on, 20)];
    record.turn_on(turned_on.hash(), 0, PersonAt::ThisComputer, Timestamp(20));
    let found = version_in_use(&id(), &record, &versions).unwrap().unwrap();
    assert_eq!(found.definition, turned_on);
    assert_eq!(found.in_use.hash, turned_on.hash());

    // Turned off, it is still the version that was last in use.
    record.turn_off(PersonAt::ThisComputer, Timestamp(20));
    assert!(version_in_use(&id(), &record, &versions).unwrap().is_some());
}

#[test]
fn a_kept_version_that_is_not_what_was_turned_on_is_refused_in_plain_words() {
    let turned_on = says_hello();
    let other = apply_edits(&turned_on, &[add(1, notify("tell"))], &builtin_actions())
        .unwrap()
        .definition;
    let mut record = DeskRecord::default();
    record.turn_on(turned_on.hash(), 0, PersonAt::ThisComputer, Timestamp(20));

    // Another text sits where the version in use should be.
    let said = version_in_use(&id(), &record, &[kept(&other, 20)]).unwrap_err();
    assert_eq!(
        said,
        "The version of this workflow that is kept is not the one that was turned on, so Sovra \
         will not run it. Turn it on again."
    );
    // The version is not there at all.
    let said = version_in_use(&id(), &record, &[]).unwrap_err();
    assert!(said.contains("can no longer be found"), "{said}");
    // It cannot be read.
    let broken = ArtifactVersion {
        content: "{ not a workflow".into(),
        saved_at: Timestamp(20),
    };
    let said = version_in_use(&id(), &record, &[broken]).unwrap_err();
    assert!(said.contains("cannot be read"), "{said}");
    // The same text under another workflow's name is not this workflow's.
    let mut elsewhere = turned_on;
    elsewhere.id = WorkflowId::from("art-9-9");
    let mut record = DeskRecord::default();
    record.turn_on(elsewhere.hash(), 0, PersonAt::ThisComputer, Timestamp(20));
    assert!(version_in_use(&id(), &record, &[kept(&elsewhere, 20)]).is_err());
}

#[test]
fn an_older_version_is_found_by_its_hash_for_a_run_that_started_with_it() {
    let first = says_hello();
    let second = apply_edits(&first, &[add(1, notify("tell"))], &builtin_actions())
        .unwrap()
        .definition;
    let versions = [kept(&first, 10), kept(&second, 30)];
    assert_eq!(
        version_with_hash(&id(), &versions, first.hash()),
        Some(first.clone())
    );
    assert_eq!(
        version_with_hash(&id(), &versions, second.hash()),
        Some(second.clone())
    );
    let never_kept = apply_edits(&second, &[rename("Third")], &builtin_actions())
        .unwrap()
        .definition;
    assert_eq!(version_with_hash(&id(), &versions, never_kept.hash()), None);
    // Another workflow's versions are not searched for it.
    assert_eq!(
        version_with_hash(&WorkflowId::from("art-9-9"), &versions, first.hash()),
        None
    );
}

// ---------------------------------------------------------------------------
// What is asked before it runs
// ---------------------------------------------------------------------------

/// What Sovra saved of a workflow that was on before `on_since` and the chat it
/// talks in were written down.
#[test]
fn a_record_from_before_keeps_the_time_its_clock_was_started() {
    let hash = serde_json::to_string(&says_hello().hash()).unwrap();
    let saved = format!(
        r#"{{"revision":3,"on":true,"in_use":{{"hash":{hash},"version":0,"by":"this_computer","at":77}}}}"#
    );
    let mut record = DeskRecord::from_json(&saved).unwrap();
    assert_eq!(record.starts_since(), Some(Timestamp(77)));
    assert_eq!(record.home_chat, None);
    let written = serde_json::to_string(&record).unwrap();
    assert!(!written.contains("on_since"), "{written}");
    assert!(!written.contains("home_chat"), "{written}");
    record.turn_off(PersonAt::ThisComputer, Timestamp(90));
    assert_eq!(record.starts_since(), None);
}

#[test]
fn a_workflow_that_only_talks_asks_for_nothing_and_one_that_moves_a_file_does() {
    let quiet = view_of(&says_hello(), &DeskRecord::default(), &[]);
    assert_eq!(quiet.new_to_agree, None);
    assert!(!quiet.starts_by_itself && !quiet.put_to_use());

    let mut moves = says_hello();
    moves.steps.push(act(
        "move",
        "files.move",
        &[
            ("file", "a.pdf"),
            ("from", "/home/sam/Invoices"),
            ("into", "/home/sam/Paid"),
        ],
    ));
    let first = view_of(&moves, &DeskRecord::default(), &[])
        .new_to_agree
        .expect("moving a file is asked about");
    assert!(first.first && !first.goes_live);
    assert_eq!(first.lead(), "The first time it runs, this will:");
    assert_eq!(first.also(), None);
    let words = first.words();
    assert!(words.contains("\"/home/sam/Paid\""), "{words}");

    // Agreed to, nothing in it is new. Changed so that it does more, that is.
    let mut record = DeskRecord::default();
    record.turn_on(moves.hash(), 0, PersonAt::ThisComputer, Timestamp(5));
    let versions = [kept(&moves, 5)];
    let same = view_of(&moves, &record, &versions);
    assert_eq!((same.new_to_agree, same.waits_to_go_live), (None, false));
    let mut more = moves.clone();
    more.steps.push(act(
        "again",
        "files.move",
        &[
            ("file", "b.pdf"),
            ("from", "/home/sam/Invoices"),
            ("into", "/home/sam/Public"),
        ],
    ));
    let changed = view_of(&more, &record, &versions);
    let new = changed.new_to_agree.expect("another folder is new");
    assert!(!new.first && new.goes_live && changed.waits_to_go_live);
    assert_eq!(new.sentences.len(), 1);
    assert!(new.also().is_some(), "it says that what starts changes too");
    // A version that cannot be read any more says all of it again.
    let not_known = view_of(&more, &record, &[]).new_to_agree;
    assert_eq!(not_known.map(|new| new.sentences.len()), Some(2));
}

#[test]
fn a_row_has_what_a_small_picture_of_the_workflow_needs() {
    let row = WorkflowRow::of(&view_of(&says_hello(), &DeskRecord::default(), &[]));
    assert_eq!(row.hash, Some(says_hello().hash()));
    assert_eq!(row.when, Some(When::ByHand));
    assert_eq!(row.glance, [StepGlance::Do(ActionName::from("chat.say"))]);
    assert!(!row.put_to_use && !row.waits_to_go_live);
}

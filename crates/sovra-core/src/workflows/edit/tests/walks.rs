//! Every small workflow beside others, each gone through for every set of answers.
//!
//! What a change can do more than what was agreed is worked out here a second time, and in
//! another way: by going through both workflows as a run does. A person agreed to what is
//! done outside Sovra when they give certain answers, and to what they are asked before it.
//! When the new workflow does something there that the old one did not do for the same
//! answers, or does it before something is answered that was answered before it, or does it
//! more often, the change has to say something.
//!
//! This has no code in common with what it checks: it knows only how a run goes on. An
//! answer is known by the words of its question, since that is all a person sees of it.

use std::fmt::Write as _;

use super::super::reach::new_outside_since;
use super::*;
use crate::workflows::builtin::builtin_actions;
use crate::workflows::definition::{AskStep, DoStep};
use crate::workflows::{connected_name, connected_services, with_connected};

/// What the two questions ask. Nothing else tells a person which is which.
const ASKED: [&str; 2] = ["Is it paid?", "Are you sure?"];
/// Every set of answers to both: a bit for each yes.
const EVERY_ANSWER: std::ops::Range<u8> = 0..4;

/// What one step does. Questions are known by their place in [`ASKED`].
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Does {
    /// One of the two things that reach outside Sovra.
    Reaches(usize),
    /// Reads a file on this computer.
    Reads,
    /// Asks for a yes. A no ends the run.
    AsksForAYes(usize),
    /// Asks for yes or no, and goes on with either.
    AsksWhich(usize),
    /// What is done after a yes to that, and what after a no.
    Ways(usize, Vec<Small>, Vec<Small>),
    Stops,
}

/// A step, and the name nobody is shown.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Small {
    name: u8,
    does: Does,
}

/// Names from here on are new ones.
const NEW_NAMES: u8 = 100;

fn small(does: Does) -> Small {
    Small { name: 0, does }
}

fn steps_in(steps: &[Small]) -> usize {
    let inside = |step: &Small| match &step.does {
        Does::Ways(_, yes, no) => steps_in(yes) + steps_in(no),
        Does::Reaches(_)
        | Does::Reads
        | Does::AsksForAYes(_)
        | Does::AsksWhich(_)
        | Does::Stops => 0,
    };
    steps.iter().map(|step| 1 + inside(step)).sum()
}

// ---------------------------------------------------------------------------
// Going through one
// ---------------------------------------------------------------------------

/// For each of the two things, and then for the reading: every time it is done, what was
/// answered before it.
type Done = [Vec<u8>; 3];
/// Where the reading stands in it.
const READING: usize = 2;

/// Goes on through `steps`, and says whether the run is still going after them.
fn go_through(steps: &[Small], answers: u8, answered: &mut u8, done: &mut Done) -> bool {
    steps.iter().all(|step| match &step.does {
        Does::Reaches(which) => {
            done[*which].push(*answered);
            true
        }
        Does::Reads => {
            done[READING].push(*answered);
            true
        }
        Does::AsksForAYes(asked) => {
            *answered |= 1 << asked;
            answers & (1 << asked) != 0
        }
        Does::AsksWhich(asked) => {
            *answered |= 1 << asked;
            true
        }
        Does::Ways(asked, yes, no) => {
            let way = if answers & (1 << asked) != 0 { yes } else { no };
            go_through(way, answers, answered, done)
        }
        Does::Stops => false,
    })
}

/// What is done outside Sovra for every set of answers.
fn walks(steps: &[Small]) -> Vec<Done> {
    let walk = |answers| {
        let mut done = Done::default();
        go_through(steps, answers, &mut 0, &mut done);
        done
    };
    EVERY_ANSWER.map(walk).collect()
}

/// Which of the two things are done at all, a bit for each.
fn things_in(walks: &[Done]) -> u8 {
    let is_done = |which: usize| walks.iter().any(|done| !done[which].is_empty());
    u8::from(is_done(0)) | u8::from(is_done(1)) << 1
}

/// How a new workflow does more than the old one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum More {
    /// Something is done for answers it was not done for.
    ForOtherAnswers,
    /// It is done before something is answered that was answered before it.
    BeforeAnAnswer,
    /// It is done again, more often than before.
    Again,
}

/// How `now` does more than `was` for some answers, when it does. What only reads on this
/// computer is no part of it.
fn does_more(was: &[Done], now: &[Done]) -> Option<More> {
    let is_more = |(was, now): (&Vec<u8>, &Vec<u8>)| {
        // What was answered only grows on the way, so the first belongs to the first.
        let mut both = was.iter().zip(now);
        if was.is_empty() && !now.is_empty() {
            Some(More::ForOtherAnswers)
        } else if both.any(|(was, now)| was & !now != 0) {
            Some(More::BeforeAnAnswer)
        } else {
            (now.len() > was.len()).then_some(More::Again)
        }
    };
    let things = |walks: &'_ [Done]| -> Vec<Vec<u8>> {
        let each = walks.iter().flat_map(|done| done[..READING].iter());
        each.cloned().collect()
    };
    let (was, now) = (things(was), things(now));
    was.iter().zip(&now).filter_map(is_more).min()
}

// ---------------------------------------------------------------------------
// Making them
// ---------------------------------------------------------------------------

/// Whether a run could go through it: an **If** looks at something that was asked before,
/// no question comes twice on one way, and nothing stands after a **Stop**.
fn holds(steps: &[Small], mut asked: u8, mut to_choose: u8) -> Option<u8> {
    for (at, step) in steps.iter().enumerate() {
        match &step.does {
            Does::Reaches(_) | Does::Reads => {}
            Does::AsksForAYes(which) | Does::AsksWhich(which) => {
                if asked & (1 << which) != 0 {
                    return None;
                }
                asked |= 1 << which;
                if matches!(step.does, Does::AsksWhich(_)) {
                    to_choose |= 1 << which;
                }
            }
            Does::Ways(which, yes, no) => {
                if to_choose & (1 << which) == 0 || (yes.is_empty() && no.is_empty()) {
                    return None;
                }
                asked = holds(yes, asked, to_choose)? | holds(no, asked, to_choose)?;
            }
            Does::Stops => {
                if at + 1 != steps.len() {
                    return None;
                }
            }
        }
    }
    Some(asked)
}

fn every_kind() -> Vec<Does> {
    vec![
        Does::Reaches(0),
        Does::Reaches(1),
        Does::Reads,
        Does::AsksForAYes(0),
        Does::AsksForAYes(1),
        Does::AsksWhich(0),
        Does::AsksWhich(1),
        Does::Stops,
    ]
}

/// Every list of exactly `size` steps, good or not.
fn lists(size: usize) -> Vec<Vec<Small>> {
    if size == 0 {
        return vec![Vec::new()];
    }
    let mut every = Vec::new();
    for first in 1..=size {
        let firsts: Vec<Does> = if first == 1 {
            every_kind()
        } else {
            let mut ways = Vec::new();
            for in_yes in 0..first {
                for yes in lists(in_yes) {
                    for no in lists(first - 1 - in_yes) {
                        ways.extend([0, 1].map(|asked| Does::Ways(asked, yes.clone(), no.clone())));
                    }
                }
            }
            ways
        };
        for rest in lists(size - first) {
            for first in &firsts {
                let mut steps = vec![small(first.clone())];
                steps.extend(rest.iter().cloned());
                every.push(steps);
            }
        }
    }
    every
}

/// Every workflow of up to `most` steps, the smallest first, with its steps named in order.
fn every_workflow(most: usize) -> Vec<Vec<Small>> {
    let mut every = Vec::new();
    for size in 0..=most {
        let mut of_size = lists(size);
        of_size.retain(|steps| holds(steps, 0, 0).is_some());
        for steps in &mut of_size {
            let names: Vec<u8> = (0..).take(size).collect();
            name_in_order(steps, &mut names.iter());
        }
        every.append(&mut of_size);
    }
    every
}

fn name_in_order(steps: &mut [Small], names: &mut std::slice::Iter<'_, u8>) {
    for step in steps {
        step.name = *names.next().expect("a name for every step");
        if let Does::Ways(_, yes, no) = &mut step.does {
            name_in_order(yes, names);
            name_in_order(no, names);
        }
    }
}

/// The question that comes first in the order of the steps.
fn first_asked(steps: &[Small]) -> Option<usize> {
    steps.iter().find_map(|step| match &step.does {
        Does::AsksForAYes(asked) | Does::AsksWhich(asked) => Some(*asked),
        Does::Ways(_, yes, no) => first_asked(yes).or_else(|| first_asked(no)),
        Does::Reaches(_) | Does::Reads | Does::Stops => None,
    })
}

/// Every way to name `size` steps when a step can have the name of one of `old` steps, each
/// once, or a new one.
fn every_naming(size: usize, old: usize) -> Vec<Vec<u8>> {
    let mut every = vec![Vec::new()];
    for at in 0..size {
        let mut longer = Vec::new();
        for names in every {
            let new = NEW_NAMES + u8::try_from(at).unwrap();
            let kept = (0..u8::try_from(old).unwrap()).filter(|name| !names.contains(name));
            for name in kept.chain([new]) {
                let mut names = names.clone();
                names.push(name);
                longer.push(names);
            }
        }
        every = longer;
    }
    every
}

/// Every step of `steps`, with what is left without it.
fn without_one(steps: &[Small]) -> Vec<(Small, Vec<Small>)> {
    let mut every = Vec::new();
    for (at, step) in steps.iter().enumerate() {
        let mut rest = steps.to_vec();
        rest.remove(at);
        every.push((step.clone(), rest));
        if let Does::Ways(asked, yes, no) = &step.does {
            let mut in_place = |taken: Small, yes: Vec<Small>, no: Vec<Small>| {
                let mut all = steps.to_vec();
                all[at].does = Does::Ways(*asked, yes, no);
                every.push((taken, all));
            };
            for (taken, yes) in without_one(yes) {
                in_place(taken, yes, no.clone());
            }
            for (taken, no) in without_one(no) {
                in_place(taken, yes.clone(), no);
            }
        }
    }
    every
}

/// `steps` with one more, in every place there is.
fn with_one_more(steps: &[Small], more: &Small) -> Vec<Vec<Small>> {
    let mut every = Vec::new();
    for at in 0..=steps.len() {
        let mut all = steps.to_vec();
        all.insert(at, more.clone());
        every.push(all);
    }
    every.extend(one_inside(steps, &|list| with_one_more(list, more)));
    every
}

/// `steps` with one of them doing something else under its name, or put into an **If**.
fn with_one_other(steps: &[Small], new_name: u8) -> Vec<Vec<Small>> {
    let mut every = Vec::new();
    for (at, step) in steps.iter().enumerate() {
        let mut put = |instead: Small| {
            let mut all = steps.to_vec();
            all[at] = instead;
            every.push(all);
        };
        for does in every_kind() {
            if does != step.does {
                put(Small {
                    name: step.name,
                    does,
                });
            }
        }
        for asked in [0, 1] {
            let ways = [
                Does::Ways(asked, vec![step.clone()], Vec::new()),
                Does::Ways(asked, Vec::new(), vec![step.clone()]),
            ];
            for does in ways {
                put(Small {
                    name: new_name,
                    does,
                });
            }
            if let Does::Ways(old, yes, no) = &step.does {
                let mut does = vec![Does::Ways(asked, no.clone(), yes.clone())];
                if *old != asked {
                    does.push(Does::Ways(asked, yes.clone(), no.clone()));
                }
                for does in does {
                    put(Small {
                        name: step.name,
                        does,
                    });
                }
            }
        }
    }
    every.extend(one_inside(steps, &|list| with_one_other(list, new_name)));
    every
}

/// `steps` with one list inside an **If** changed.
fn one_inside(steps: &[Small], change: &dyn Fn(&[Small]) -> Vec<Vec<Small>>) -> Vec<Vec<Small>> {
    let mut every = Vec::new();
    for (at, step) in steps.iter().enumerate() {
        if let Does::Ways(asked, yes, no) = &step.does {
            let ways = change(yes)
                .into_iter()
                .map(|yes| Does::Ways(*asked, yes, no.clone()));
            let other = change(no)
                .into_iter()
                .map(|no| Does::Ways(*asked, yes.clone(), no));
            for does in ways.chain(other) {
                let mut all = steps.to_vec();
                all[at].does = does;
                every.push(all);
            }
        }
    }
    every
}

/// Everything one change can make of `steps`: a step less, a step more, one somewhere else,
/// one that does something else. A step more is called `new_name`.
fn after_one_change(steps: &[Small], new_name: u8) -> Vec<Vec<Small>> {
    let mut every = with_one_other(steps, new_name);
    for (taken, rest) in without_one(steps) {
        every.extend(with_one_more(&rest, &taken));
        every.push(rest);
    }
    for does in every_kind() {
        let name = new_name;
        every.extend(with_one_more(steps, &Small { name, does }));
    }
    every.retain(|after| after != steps && holds(after, 0, 0).is_some());
    every.sort();
    every.dedup();
    every
}

/// Two larger workflows, the second made from the first: up to four steps with some changes
/// made by chance, and then some more. Now and then the steps get each other's names.
fn larger_pair(start: &[Small], rng: &mut Seeded) -> (Vec<Small>, Vec<Small>) {
    let mut name = NEW_NAMES;
    let mut changed = |steps: &[Small], times: usize, rng: &mut Seeded| {
        let mut steps = steps.to_vec();
        for _ in 0..times {
            let mut every = after_one_change(&steps, name);
            name += 1;
            if !every.is_empty() {
                steps = every.swap_remove(rng.below(every.len()));
            }
        }
        steps
    };
    let was = changed(start, 1 + rng.below(4), rng);
    let mut now = changed(&was, 1 + rng.below(4), rng);
    if rng.below(3) == 0 {
        let mut names = Vec::new();
        names_in(&now, &mut names);
        let by = rng.below(names.len().max(1));
        names.rotate_left(by);
        name_in_order(&mut now, &mut names.iter());
    }
    (was, now)
}

fn names_in(steps: &[Small], names: &mut Vec<u8>) {
    for step in steps {
        names.push(step.name);
        if let Does::Ways(_, yes, no) = &step.does {
            names_in(yes, names);
            names_in(no, names);
        }
    }
}

// ---------------------------------------------------------------------------
// Writing them down for Sovra
// ---------------------------------------------------------------------------

/// What the two things are that reach outside Sovra.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Things {
    /// Two files are moved into the same folder.
    TwoFiles,
    /// Something is looked up in an app, and a file is moved.
    ALookUpAndAFile,
    /// Two things are looked up in the same app.
    TwoLookUps,
}

const EVERY_THINGS: [Things; 3] = [
    Things::TwoFiles,
    Things::ALookUpAndAFile,
    Things::TwoLookUps,
];

fn a_step(name: u8, action: impl Into<ActionName>, inputs: &[(&str, &str)]) -> Step {
    let inputs = inputs
        .iter()
        .map(|(input, words)| ((*input).to_owned(), text(words)));
    Step::Do(DoStep {
        id: named_so(name),
        action: action.into(),
        connection: None,
        inputs: inputs.collect(),
    })
}

fn named_so(name: u8) -> StepId {
    id(&format!("s{name}"))
}

fn moves(name: u8, file: &str) -> Step {
    let inputs = [
        ("file", file),
        ("from", "/home/sam/In"),
        ("into", "/home/sam/Paid"),
    ];
    a_step(name, "files.move", &inputs)
}

fn looks_up(name: u8, words: &str) -> Step {
    let action = connected_name("svc-n", "notion-search");
    a_step(name, action, &[("query", words)])
}

fn asks_for(name: u8, asked: usize, answer: AskKind) -> Step {
    Step::AskMeFirst(AskStep {
        id: named_so(name),
        question: Template::plain(ASKED[asked]),
        who: vec![Who::Me],
        answer,
        expires_after_ms: 600_000,
        on_expiry: OnExpiry::Refuse,
    })
}

/// The steps as Sovra keeps them. `asked` has the name of each question on the way here.
fn written(steps: &[Small], things: Things, mut asked: [u8; 2]) -> Vec<Step> {
    let mut all = Vec::with_capacity(steps.len());
    for Small { name, does } in steps {
        let name = *name;
        all.push(match does {
            Does::Reaches(which) => match (things, which) {
                (Things::TwoFiles, 0) => moves(name, "a.pdf"),
                (Things::TwoFiles, _) => moves(name, "x.pdf"),
                (Things::ALookUpAndAFile | Things::TwoLookUps, 0) => looks_up(name, "rent"),
                (Things::ALookUpAndAFile, _) => moves(name, "a.pdf"),
                (Things::TwoLookUps, _) => looks_up(name, "dogs"),
            },
            Does::Reads => {
                let inputs = [("folder", "/home/sam/Letters"), ("file", "b.txt")];
                a_step(name, "files.read_text", &inputs)
            }
            Does::AsksForAYes(which) => {
                asked[*which] = name;
                asks_for(name, *which, AskKind::Approval)
            }
            Does::AsksWhich(which) => {
                asked[*which] = name;
                let options = ["Yes", "No"].map(str::to_owned).to_vec();
                asks_for(name, *which, AskKind::Choice { options })
            }
            Does::Ways(which, yes, no) => Step::If(IfStep {
                id: named_so(name),
                left: Reference {
                    step: named_so(asked[*which]),
                    field: vec!["choice".to_owned()],
                },
                test: Comparison::Equals { value: text("Yes") },
                then: written(yes, things, asked),
                otherwise: written(no, things, asked),
            }),
            Does::Stops => Step::Stop(StopStep {
                id: named_so(name),
                message: Template::plain("That is all"),
            }),
        });
    }
    all
}

/// One workflow in every form it is needed in.
struct Made {
    steps: Vec<Small>,
    walks: Vec<Done>,
}

impl Made {
    fn new(steps: Vec<Small>) -> Self {
        let walks = walks(&steps);
        Self { steps, walks }
    }

    fn definition(&self, things: Things) -> Definition {
        workflow(written(&self.steps, things, [0; 2]))
    }
}

/// For a person who reads that a pair breaks the rule.
fn as_text(steps: &[Small], deep: usize) -> String {
    let mut text = String::new();
    for Small { name, does } in steps {
        let line = match does {
            Does::Reaches(which) => format!("thing {which}"),
            Does::Reads => "read a file here".to_owned(),
            Does::AsksForAYes(asked) => format!("ask for a yes: {}", ASKED[*asked]),
            Does::AsksWhich(asked) => format!("ask yes or no: {}", ASKED[*asked]),
            Does::Ways(asked, ..) => format!("if yes to {}", ASKED[*asked]),
            Does::Stops => "stop".to_owned(),
        };
        let space = "    ".repeat(deep);
        writeln!(text, "{space}s{name}  {line}").unwrap();
        if let Does::Ways(_, yes, no) = does {
            text.push_str(&as_text(yes, deep + 1));
            writeln!(text, "{space}    if no").unwrap();
            text.push_str(&as_text(no, deep + 1));
        }
    }
    text
}

// ---------------------------------------------------------------------------
// The comparison
// ---------------------------------------------------------------------------

/// What came of some of the pairs.
#[derive(Default)]
struct Found {
    pairs: usize,
    /// Those where the new one does more.
    more: usize,
    /// Those that go the same way for every answer.
    alike: usize,
    /// Those of them where a person is asked all the same, by what they are asked about,
    /// with the smallest of them.
    needless: BTreeMap<Vec<WideningKind>, (usize, Broken)>,
    /// The smallest where the new one does more and nothing is said, for each list.
    broken: BTreeMap<(&'static str, More), (usize, Broken)>,
}

/// The size of a pair, and the pair for a person to read. The smaller the size, the easier
/// it is to see why.
type Broken = (usize, String);

fn note<K: Ord>(all: &mut BTreeMap<K, (usize, Broken)>, key: K, times: usize, one: Broken) {
    match all.entry(key) {
        std::collections::btree_map::Entry::Vacant(free) => {
            free.insert((times, one));
        }
        std::collections::btree_map::Entry::Occupied(mut known) => {
            let (count, smallest) = known.get_mut();
            *count += times;
            if one < *smallest {
                *smallest = one;
            }
        }
    }
}

impl Found {
    fn join(&mut self, other: Self) {
        self.pairs += other.pairs;
        self.more += other.more;
        self.alike += other.alike;
        for (kinds, (times, one)) in other.needless {
            note(&mut self.needless, kinds, times, one);
        }
        for (list, (times, one)) in other.broken {
            note(&mut self.broken, list, times, one);
        }
    }

    fn compare(&mut self, was: &Made, now: &Made, things: Things, catalogue: &ActionCatalogue) {
        self.pairs += 1;
        let more = does_more(&was.walks, &now.walks);
        let alike = was.walks == now.walks;
        self.more += usize::from(more.is_some());
        self.alike += usize::from(alike);
        if more.is_none() && !alike {
            return;
        }
        let (before, after) = (was.definition(things), now.definition(things));
        let asked = new_outside_since(&before, &after, catalogue).sentences;
        if more.is_none() && asked.is_empty() {
            return;
        }
        let every = widenings_and_words(&before, &after, catalogue).0;
        let pair = || {
            let size = steps_in(&was.steps) + steps_in(&now.steps);
            let (was, now) = (as_text(&was.steps, 1), as_text(&now.steps, 1));
            let text = format!("{things:?}\n  agreed:\n{was}  now:\n{now}  asked: {asked:#?}");
            (size, text)
        };
        if let Some(more) = more {
            if every.is_empty() {
                note(&mut self.broken, ("what is new", more), 1, pair());
            }
            if asked.is_empty() {
                note(
                    &mut self.broken,
                    ("what is asked before a run", more),
                    1,
                    pair(),
                );
            }
        } else {
            let kinds: BTreeSet<_> = every.iter().map(|one| one.kind).collect();
            note(&mut self.needless, kinds.into_iter().collect(), 1, pair());
        }
    }

    fn said(&self) -> String {
        let mut text = format!(
            "{} pairs, {} do more, {} go the same way\n",
            self.pairs, self.more, self.alike
        );
        for ((list, more), (times, (_, smallest))) in &self.broken {
            writeln!(
                text,
                "\n{times} do more ({more:?}), and {list} is empty. The smallest:\n{smallest}"
            )
            .unwrap();
        }
        let mut needless: Vec<_> = self.needless.iter().collect();
        needless.sort_by_key(|(_, (times, _))| std::cmp::Reverse(*times));
        let asked: usize = needless.iter().map(|(_, (times, _))| times).sum();
        writeln!(text, "\n{asked} go the same way and are asked about:").unwrap();
        for (kinds, (times, (_, smallest))) in needless.iter().take(8) {
            writeln!(text, "\n{times} times {kinds:?}. The smallest:\n{smallest}").unwrap();
        }
        text
    }
}

/// Which pairs are looked at, of all there are: one in so many.
struct Part {
    /// Of every pair of workflows of up to three steps that do the same things, under all
    /// names.
    pairs: usize,
    /// Of everything one change makes of a workflow of up to four steps.
    one_change: usize,
    /// Of everything two changes make of one of up to four steps.
    two_changes: usize,
    /// So many larger ones, each made by chance.
    larger: usize,
    things: &'static [Things],
    side_by_side: usize,
}

/// Compares what `part` names, and gives what came of it.
fn compare(part: &Part) -> Found {
    let catalogue = with_connected(builtin_actions(), &connected_services());
    let every: Vec<Made> = every_workflow(4).into_iter().map(Made::new).collect();
    // The two questions can trade places in both at once, so of each such pair one is
    // enough: the one where the first question comes first in what was agreed.
    let agreed: Vec<&Made> = every
        .iter()
        .filter(|one| first_asked(&one.steps).is_none_or(|first| first == 0))
        .collect();
    let up_to_three: Vec<&Made> = every
        .iter()
        .filter(|one| steps_in(&one.steps) <= 3)
        .collect();
    let mut namings = BTreeMap::new();
    for (now, was) in (0..=3).flat_map(|now| (0..=3).map(move |was| (now, was))) {
        namings.insert((now, was), every_naming(now, was));
    }
    let of_worker = |worker: usize| {
        let mut found = Found::default();
        // Each kind of pair is counted by itself, over all that there are.
        let mut counted = [0_usize; 3];
        let mut is_next = |kind: usize, one_in: usize| {
            counted[kind] += 1;
            one_in != 0 && counted[kind].is_multiple_of(one_in)
        };
        for (at, was) in agreed.iter().enumerate() {
            if at % part.side_by_side != worker {
                continue;
            }
            for things in part.things {
                let size = steps_in(&was.steps);
                // Two look-ups are two different calls of one action, as two files are.
                if size <= 3 && *things != Things::TwoLookUps {
                    // One that does something the other never does is told apart by that
                    // alone, and one that does nothing has nothing to say.
                    let known = things_in(&was.walks);
                    let same_things = up_to_three.iter().filter(|now| {
                        let things = things_in(&now.walks);
                        things != 0 && things & !known == 0
                    });
                    for now in same_things {
                        for names in &namings[&(steps_in(&now.steps), size)] {
                            if is_next(0, part.pairs) {
                                let mut steps = now.steps.clone();
                                name_in_order(&mut steps, &mut names.iter());
                                let now = Made::new(steps);
                                found.compare(was, &now, *things, &catalogue);
                            }
                        }
                    }
                }
                for steps in after_one_change(&was.steps, NEW_NAMES) {
                    if part.two_changes != 0 {
                        for twice in after_one_change(&steps, NEW_NAMES + 1) {
                            if is_next(2, part.two_changes) {
                                found.compare(was, &Made::new(twice), *things, &catalogue);
                            }
                        }
                    }
                    if is_next(1, part.one_change) {
                        found.compare(was, &Made::new(steps), *things, &catalogue);
                    }
                }
            }
        }
        let mut rng = Seeded(u64::try_from(worker).unwrap() ^ 0x3A1C);
        for at in 0..part.larger / part.side_by_side {
            let (was, now) = larger_pair(&every[rng.below(every.len())].steps, &mut rng);
            let things = part.things[at % part.things.len()];
            found.compare(&Made::new(was), &Made::new(now), things, &catalogue);
        }
        found
    };
    let mut all = Found::default();
    std::thread::scope(|scope| {
        let workers: Vec<_> = (0..part.side_by_side)
            .map(|worker| scope.spawn(move || of_worker(worker)))
            .collect();
        for worker in workers {
            all.join(worker.join().expect("a comparison ended early"));
        }
    });
    all
}

#[test]
fn whatever_a_small_change_does_more_is_said() {
    let found = compare(&Part {
        pairs: 997,
        one_change: 101,
        two_changes: 0,
        larger: 150,
        things: &EVERY_THINGS,
        side_by_side: 1,
    });
    println!("{}", found.said());
    assert!(found.more > 100, "{}", found.said());
    assert!(found.broken.is_empty(), "{}", found.said());
}

/// Every pair of workflows of up to three steps under every name, everything one change
/// makes of up to four, and some larger ones. Run it after any change to what a change
/// can do more, and read what it prints: the questions that mean nothing are counted there.
/// `cargo nextest run -p sovra-core --run-ignored only --no-capture whatever_any_small`
#[test]
#[ignore = "goes through every small workflow, which takes most of a minute on all cores"]
fn whatever_any_small_change_does_more_is_said() {
    let found = compare(&Part {
        pairs: 1,
        one_change: 1,
        two_changes: 97,
        larger: 20_000,
        things: &EVERY_THINGS,
        side_by_side: std::thread::available_parallelism().map_or(1, usize::from),
    });
    println!("{}", found.said());
    assert!(found.broken.is_empty(), "{}", found.said());
}

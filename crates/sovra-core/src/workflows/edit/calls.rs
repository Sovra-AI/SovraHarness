//! Which calls of a workflow were agreed to, each where it stands.
//!
//! What a person agrees to is a list of calls: what is done, with everything that is
//! handed over. Each stands somewhere: certain answers lead to it, and certain questions,
//! waits and Stops come before it. A call of the new version is as before only when an old
//! one of the same call covers it. No other answers may lead to it, and whatever came
//! before the old one has to come before it. Each old one covers one new one, so the same
//! call once more is new as well.
//!
//! No step is taken for another here because of its name. Nobody is shown the name, and a
//! step can keep it and do what another one did. Of a call nobody agreed to anywhere the
//! step's own sentence says all there is. Where it took the place of another use of its
//! action under the same name, what came before that one is still said, since the new words
//! alone do not make the change one that lets the workflow do more.
//!
//! Two calls no run ever makes both of, one in each way of an **If**, are covered by one
//! old one. So is one call by two old ones that stood in both ways of an **If**.
//!
//! This is about calls that change something or leave this computer. A step that only
//! reads here is held to nothing, and hides nothing either: what came before the calls
//! after it is looked for in the whole workflow and not only in front of it.

use std::cell::OnceCell;
use std::collections::{BTreeMap, BTreeSet};

use super::questions::Questions;
use super::{Reading, Way};
use crate::workflows::definition::{DoStep, Step, StepId, references_of};
use crate::workflows::effects::ActionCatalogue;

/// How far into the ways of one **If** in another two old calls are looked for that cover
/// a new one between them.
const MOST_WAYS: usize = 4;

/// How a call gets past a gate it came after.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Past {
    /// The gate is taken out, or is something else now.
    Gone,
    /// The call is made before it.
    Sooner,
    /// The gate moved to where it is met for fewer answers.
    Sometimes,
}

/// A call that nobody agreed to where it stands now, held to the old one that is nearest.
pub(super) struct NotAgreed<'a> {
    pub step: &'a DoStep,
    /// It is made for other answers as well.
    pub in_other_cases: bool,
    /// What it came after and does not any more, by its row as it was.
    pub past: Vec<(usize, Past)>,
    /// It lacks nothing, but every old one of the same call is there already. The row of
    /// the first of those, the same for all that make it.
    pub once_more: Option<usize>,
}

/// Where a call stands.
struct Place {
    /// Its row, in the order of the step list.
    row: usize,
    /// Which spot of its workflow this is, counted from 0. Calls beside each other, with
    /// nothing between them that can hold a run up, stand at the same one.
    spot: usize,
    /// The answers it is made for: those of the **If** steps around it, and those that
    /// did not end the run at a **Stop** before it.
    leads: Vec<Way>,
    /// The rows of the questions, waits and Stops a run can meet on its way to it.
    gates: Vec<usize>,
}

impl Place {
    /// Where the calls in `rows` stand, and at how many spots.
    fn of_each(reading: &Reading<'_>, rows: impl Iterator<Item = usize>) -> (Vec<Self>, usize) {
        let mut places: Vec<Self> = Vec::new();
        // The first place at each spot, by its place in `places`.
        let mut spots: Vec<usize> = Vec::new();
        for row in rows {
            let mut place = Self::of(reading, row);
            let is_here = |first: &usize| {
                places.get(*first).is_some_and(|first| {
                    first.gates == place.gates
                        && first.leads == place.leads
                        && reading.around(first.row) == reading.around(row)
                })
            };
            place.spot = spots.iter().position(is_here).unwrap_or_else(|| {
                spots.push(places.len());
                spots.len() - 1
            });
            places.push(place);
        }
        (places, spots.len())
    }

    fn of(reading: &Reading<'_>, row: usize) -> Self {
        let mut leads = reading.around(row).to_vec();
        let mut gates = Vec::new();
        for gate in reading.gates.iter().copied().take_while(|gate| *gate < row) {
            let around = reading.around(gate);
            // In the other way of an **If**, it is never met when this call is made.
            if around.iter().any(|way| leads.contains(&way.other())) {
                continue;
            }
            gates.push(gate);
            if matches!(reading.step(gate), Some(Step::Stop(_))) {
                let mut open = around.iter().filter(|way| !leads.contains(way));
                if let (Some(way), None) = (open.next(), open.next()) {
                    leads.push(way.other());
                }
            }
        }
        Self {
            row,
            spot: 0,
            leads,
            gates,
        }
    }

    /// Whether no run ever makes both calls.
    fn is_apart_from(&self, other: &Self) -> bool {
        let mut leads = self.leads.iter();
        leads.any(|way| other.leads.contains(&way.other()))
    }
}

/// The calls of a workflow beside those it had.
pub(super) struct Calls<'r, 'a> {
    was: &'r Reading<'a>,
    now: &'r Reading<'a>,
    questions: &'r Questions<'a>,
    catalogue: &'r ActionCatalogue,
    /// By what an **If** goes by as it was, and then as it is: whether both are one. One
    /// that kept its name counts too, since what it goes by now is said by itself.
    alike: Vec<Vec<bool>>,
    /// By the row of a question, a wait or a **Stop** as it was: the row of it now.
    again: BTreeMap<usize, usize>,
    /// The rows in `again` that there are now.
    kept: BTreeSet<usize>,
    /// By the row of a step now: every row of the same call as it was.
    same: BTreeMap<usize, Vec<usize>>,
}

impl<'r, 'a> Calls<'r, 'a> {
    pub(super) fn new(
        was: &'r Reading<'a>,
        now: &'r Reading<'a>,
        questions: &'r Questions<'a>,
        catalogue: &'r ActionCatalogue,
    ) -> Self {
        let again = gates_again(was, now, questions);
        Self {
            was,
            now,
            questions,
            catalogue,
            alike: tests_alike(was, now, questions),
            kept: again.values().copied().collect(),
            again,
            same: same_calls(was, now, questions),
        }
    }

    /// Every old step that made the very same call as the one in this row now.
    pub(super) fn same(&self, row: usize) -> &[usize] {
        self.same.get(&row).map_or(&[], Vec::as_slice)
    }

    /// Where the question, the wait or the **Stop** of this row is now.
    pub(super) fn again(&self, gate: usize) -> Option<usize> {
        self.again.get(&gate).copied()
    }

    /// Whether `step` changes something or leaves this computer.
    pub(super) fn counts(&self, step: &DoStep) -> bool {
        let facts = self.catalogue.facts(&step.action);
        facts.leaves_computer || facts.strictest_class(&step.inputs).changes()
    }

    /// Every call that changes something or leaves this computer and that no old one
    /// covers.
    pub(super) fn not_agreed(&self) -> Vec<NotAgreed<'a>> {
        let counts = self.now.does().filter(|(_, step)| self.counts(step));
        let steps: Vec<(usize, &'a DoStep)> = counts.collect();
        let (new, new_spots) = Place::of_each(self.now, steps.iter().map(|(row, _)| *row));
        let (old, old_spots) = Place::of_each(self.was, self.was.does().map(|(row, _)| row));
        let mut covered = Covered {
            calls: self,
            new,
            old: old.into_iter().map(|place| (place.row, place)).collect(),
            by: BTreeMap::new(),
            between: vec![OnceCell::new(); new_spots],
            old_spots,
            stand_for: self
                .was
                .gates
                .iter()
                .map(|gate| (*gate, OnceCell::new()))
                .collect(),
        };
        let mut left = covered.those_that_stayed(&steps);
        left.retain(|one| !covered.find(*one, &mut BTreeSet::new()));
        left.retain(|one| !covered.both_ways(*one));
        left.into_iter()
            .filter_map(|one| {
                let (row, step) = *steps.get(one)?;
                if self.same(row).is_empty() {
                    let old = self.was.under_its_name(step)?;
                    let lacks = covered.lacks_of(old, one)?.clone();
                    return (!lacks.is_nothing()).then_some(NotAgreed {
                        step,
                        in_other_cases: lacks.answers,
                        past: lacks.gates,
                        once_more: None,
                    });
                }
                let lacks = covered.nearest(one)?;
                let first = self.same(row).first().copied();
                Some(NotAgreed {
                    step,
                    in_other_cases: lacks.answers,
                    once_more: first.filter(|_| lacks.is_nothing()),
                    past: lacks.gates,
                })
            })
            .collect()
    }

    /// Whether the answer `was` of an **If** as it was is the answer `now`.
    fn is_the_same_way(&self, was: Way, now: Way) -> bool {
        let both = self.alike.get(was.goes_by);
        was.side == now.side && both.and_then(|now_by| now_by.get(now.goes_by)) == Some(&true)
    }

    /// Whether the gate in the row `now` is the one that stood in the row `gate`.
    fn is_the_gate(&self, gate: usize, now: usize) -> bool {
        if self.again(gate) == Some(now) {
            return true;
        }
        match (self.was.step(gate), self.now.step(now)) {
            // Whatever it says, the run ends there.
            (Some(Step::Stop(_)), Some(Step::Stop(_))) => true,
            // It is asked in more than one place now.
            (Some(old), Some(new)) => !self.kept.contains(&now) && is_it(old, new, self.questions),
            (None, _) | (_, None) => false,
        }
    }
}

/// What a new call lacks of an old one of it.
#[derive(Clone)]
struct Lacks {
    answers: bool,
    gates: Vec<(usize, Past)>,
}

impl Lacks {
    fn is_nothing(&self) -> bool {
        !self.answers && self.gates.is_empty()
    }
}

/// Which new calls are covered so far.
struct Covered<'c, 'r, 'a> {
    calls: &'c Calls<'r, 'a>,
    new: Vec<Place>,
    /// By row.
    old: BTreeMap<usize, Place>,
    /// By the row of an old call: the new ones it covers, by their place in `new`.
    by: BTreeMap<usize, Vec<usize>>,
    /// By the spot of a new call, and then by that of an old one: what the new one lacks.
    /// When a question is taken out of a long workflow, each call after it is held to each
    /// old one of the same call more than once, and nearly all of them stand at a few
    /// spots. So this is worked out once, and only where it is asked for.
    between: Vec<OnceCell<Vec<OnceCell<Lacks>>>>,
    old_spots: usize,
    /// By the row of a gate as it was: the rows of those now that it can be.
    stand_for: BTreeMap<usize, OnceCell<Vec<usize>>>,
}

impl Covered<'_, '_, '_> {
    /// Covers every call that is made where it was under the same name, and gives the
    /// others. The result is the same without this, but it is nearly all of them.
    fn those_that_stayed(&mut self, steps: &[(usize, &DoStep)]) -> Vec<usize> {
        let mut left = Vec::new();
        for (one, (row, step)) in steps.iter().enumerate() {
            let old = self.calls.was.row(&step.id);
            let old = old.filter(|old| self.calls.same(*row).contains(old));
            match old.filter(|old| self.covers(*old, one)) {
                Some(old) => self.by.entry(old).or_default().push(one),
                None => left.push(one),
            }
        }
        left
    }

    /// Finds an old call that covers `one`. Another new one can be covered by that already
    /// and has to find another then, so that as few as possible are left over.
    fn find(&mut self, one: usize, tried: &mut BTreeSet<usize>) -> bool {
        let mut could = self.same(one);
        could.retain(|old| self.covers(*old, one));
        if let Some(old) = could.iter().find(|old| self.is_free(**old, one)) {
            self.by.entry(*old).or_default().push(one);
            return true;
        }
        for old in could {
            if tried.contains(&old) {
                continue;
            }
            // Two that would have to move are left where they are.
            let mut in_the_way = self.in_the_way(old, one);
            let (Some(other), None) = (in_the_way.next(), in_the_way.next()) else {
                continue;
            };
            drop(in_the_way);
            tried.insert(old);
            self.put(old, one, other);
            if self.find(other, tried) {
                return true;
            }
            self.put(old, other, one);
        }
        false
    }

    /// Lets the old call `old` cover `one` and no longer `other`.
    fn put(&mut self, old: usize, one: usize, other: usize) {
        let by = self.by.entry(old).or_default();
        by.retain(|kept| *kept != other);
        by.push(one);
    }

    /// Covers `one` with old calls that stood in both ways of an **If**.
    fn both_ways(&mut self, one: usize) -> bool {
        let Some(between_them) = self.between_them(one, &mut Vec::new()) else {
            return false;
        };
        for old in between_them {
            self.by.entry(old).or_default().push(one);
        }
        true
    }

    /// The old calls that cover `one` where `given` is what was answered, or none.
    fn between_them(&self, one: usize, given: &mut Vec<Way>) -> Option<BTreeSet<usize>> {
        let same = self.same(one);
        let covers = |old: &&usize| {
            if given.is_empty() {
                return self.covers(**old, one);
            }
            let both = self.old.get(*old).zip(self.new.get(one));
            both.is_some_and(|(old, new)| self.lacks(old, new, given).is_nothing())
        };
        let mut could = same.iter().filter(covers);
        if let Some(old) = could.find(|old| self.is_free(**old, one)) {
            return Some(BTreeSet::from([*old]));
        }
        if given.len() == MOST_WAYS {
            return None;
        }
        let new = self.new.get(one)?;
        let open = same.iter().find_map(|old| {
            let mut around = self.calls.was.around(*old).iter();
            let open = around.find(|way| {
                !self.is_given(**way, new, given) && !self.is_given(way.other(), new, given)
            });
            open.filter(|_| self.is_free(*old, one))
        });
        let open = *open?;
        let mut all = BTreeSet::new();
        for way in [open, open.other()] {
            given.push(way);
            let found = self.between_them(one, given);
            given.pop();
            all.extend(found?);
        }
        Some(all)
    }

    /// What `one`, which no old call covers, lacks of the nearest one. That counts as taken
    /// from then on, and one that was taken is only the nearest when all are.
    fn nearest(&mut self, one: usize) -> Option<Lacks> {
        let each = self.same(one).into_iter().filter_map(|old| {
            let lacks = self.lacks_of(old, one)?;
            Some((!self.is_free(old, one), lacks, old))
        });
        let (is_taken, lacks, old) =
            each.min_by_key(|(is_taken, lacks, _)| (*is_taken, lacks.answers, lacks.gates.len()))?;
        let lacks = lacks.clone();
        if !is_taken {
            self.by.entry(old).or_default().push(one);
        }
        Some(lacks)
    }

    /// Every old one of the same call.
    fn same(&self, one: usize) -> Vec<usize> {
        let place = self.new.get(one);
        place.map_or_else(Vec::new, |place| self.calls.same(place.row).to_vec())
    }

    /// Those `old` covers that a run can make as well as `one`.
    fn in_the_way(&self, old: usize, one: usize) -> impl Iterator<Item = usize> {
        let place = self.new.get(one);
        let by = self.by.get(&old).into_iter().flatten().copied();
        by.filter(move |other| {
            let both = place.zip(self.new.get(*other));
            both.is_some_and(|(place, other)| !place.is_apart_from(other))
        })
    }

    fn is_free(&self, old: usize, one: usize) -> bool {
        self.in_the_way(old, one).next().is_none()
    }

    fn covers(&self, old: usize, one: usize) -> bool {
        self.lacks_of(old, one).is_some_and(Lacks::is_nothing)
    }

    /// What the call `one` lacks of the old one in the row `old`.
    fn lacks_of(&self, old: usize, one: usize) -> Option<&Lacks> {
        let (old, new) = (self.old.get(&old)?, self.new.get(one)?);
        let from_here = self.between.get(new.spot)?;
        let from_here = from_here.get_or_init(|| vec![OnceCell::new(); self.old_spots]);
        let lacks = from_here.get(old.spot)?;
        Some(lacks.get_or_init(|| self.lacks(old, new, &[])))
    }

    /// The rows of the gates now that can be the one that stood in the row `gate`.
    fn stands_for(&self, gate: usize) -> &[usize] {
        let known = self.stand_for.get(&gate);
        known.map_or(&[], |known| {
            known.get_or_init(|| {
                let now = self.calls.now.gates.iter().copied();
                now.filter(|row| self.calls.is_the_gate(gate, *row))
                    .collect()
            })
        })
    }

    /// Whether `way` was always gone when the call at `new` is made and `given` was
    /// answered.
    fn is_given(&self, way: Way, new: &Place, given: &[Way]) -> bool {
        given.contains(&way)
            || new
                .leads
                .iter()
                .any(|lead| self.calls.is_the_same_way(way, *lead))
    }

    /// What the call at `new` lacks of the one at `old`, when all of `given` was answered.
    /// Of the places it only goes by what makes a spot.
    fn lacks(&self, old: &Place, new: &Place, given: &[Way]) -> Lacks {
        let (was, now) = (self.calls.was, self.calls.now);
        let answers = was
            .around(old.row)
            .iter()
            .any(|way| !self.is_given(*way, new, given));
        let mut gates = Vec::new();
        for gate in old.gates.iter().copied() {
            let around = was.around(gate);
            // It was only met for answers this call is not made for.
            if around
                .iter()
                .any(|way| self.is_given(way.other(), new, given))
            {
                continue;
            }
            let is_met_as_often = |row: usize| {
                now.around(row).iter().all(|way| {
                    let mut known = around.iter().chain(given);
                    new.leads.contains(way)
                        || known.any(|known| self.calls.is_the_same_way(*known, *way))
                })
            };
            let mut it = self.stands_for(gate).iter().copied();
            if it.any(|row| new.gates.contains(&row) && is_met_as_often(row)) {
                continue;
            }
            let past = match self.calls.again(gate) {
                None => Past::Gone,
                Some(row) if new.gates.contains(&row) => Past::Sometimes,
                Some(_) => Past::Sooner,
            };
            gates.push((gate, past));
        }
        Lacks { answers, gates }
    }
}

/// Whether two steps hold a run up in the same way, to a person who sees both. A **Stop**
/// says something, but nobody agrees to that.
fn is_it(old: &Step, new: &Step, questions: &Questions<'_>) -> bool {
    match (old, new) {
        (Step::AskMeFirst(old), Step::AskMeFirst(new)) => questions.look_the_same(old, new),
        (Step::Wait(old), Step::Wait(new)) => old.wait == new.wait,
        (Step::Stop(_), Step::Stop(_)) => true,
        (
            Step::Do(_) | Step::If(_) | Step::AskMeFirst(_) | Step::Wait(_) | Step::Stop(_),
            Step::Do(_) | Step::If(_) | Step::AskMeFirst(_) | Step::Wait(_) | Step::Stop(_),
        ) => false,
    }
}

/// Where each question, wait and **Stop** is now, by row. One that is there twice belongs
/// to one of the old ones only.
fn gates_again(
    was: &Reading<'_>,
    now: &Reading<'_>,
    questions: &Questions<'_>,
) -> BTreeMap<usize, usize> {
    let mut again = BTreeMap::new();
    let mut free: Vec<usize> = now.gates.clone();
    let mut left = Vec::new();
    for gate in &was.gates {
        let Some(old) = was.step(*gate) else {
            continue;
        };
        let name = match old {
            Step::AskMeFirst(ask) => questions.again(&ask.id),
            Step::Do(_) | Step::If(_) | Step::Wait(_) | Step::Stop(_) => Some(old.id()),
        };
        let row = name.and_then(|name| now.row(name));
        let at = free.iter().position(|free| Some(*free) == row);
        let is_of_its_kind = |row: usize| {
            now.step(row)
                .is_some_and(|new| std::mem::discriminant(new) == std::mem::discriminant(old))
        };
        match at.filter(|_| row.is_some_and(is_of_its_kind)) {
            Some(at) => {
                again.insert(*gate, free.remove(at));
            }
            None => left.push((*gate, old)),
        }
    }
    for (gate, old) in left {
        // Of a question that is said already.
        if matches!(old, Step::AskMeFirst(_)) {
            continue;
        }
        let is_new = |row: &usize| {
            let new = now.step(*row);
            new.is_some_and(|new| is_it(old, new, questions))
        };
        if let Some(at) = free.iter().position(is_new) {
            again.insert(gate, free.remove(at));
        }
    }
    again
}

/// By what an **If** goes by as it was, and then as it is now: whether both are one.
fn tests_alike(was: &Reading<'_>, now: &Reading<'_>, questions: &Questions<'_>) -> Vec<Vec<bool>> {
    let tests = was.tests.iter();
    let mut alike: Vec<Vec<bool>> = tests
        .map(|old| {
            let each = now.tests.iter();
            each.map(|new| questions.go_by_the_same(old, new)).collect()
        })
        .collect();
    for (name, new) in &now.goes_by {
        let old = was.goes_by.get(name).and_then(|old| alike.get_mut(*old));
        if let Some(kept_its_name) = old.and_then(|by| by.get_mut(*new)) {
            *kept_its_name = true;
        }
    }
    alike
}

/// By the row of a step now: the rows that made the very same call.
///
/// What a step gives is looked up by its name, so there the name counts: a step that took
/// another one's name and is used under it hands on something else than that one did. It
/// is new then, whatever it does, and so is what is handed on.
fn same_calls(
    was: &Reading<'_>,
    now: &Reading<'_>,
    questions: &Questions<'_>,
) -> BTreeMap<usize, Vec<usize>> {
    // A long workflow often does the same thing many times, so each call is looked at once.
    let mut each: Vec<(&DoStep, Vec<usize>)> = Vec::new();
    for (row, step) in was.does() {
        match each.iter_mut().find(|(one, _)| super::same_call(one, step)) {
            Some((_, rows)) => rows.push(row),
            None => each.push((step, vec![row])),
        }
    }
    let used = now.rows.iter().flat_map(|seen| references_of(seen.step));
    let used: BTreeSet<&StepId> = used.map(|from| &from.step).collect();
    let took_a_name = |step: &DoStep| {
        used.contains(&step.id)
            && match was.get(&step.id) {
                Some(Step::Do(old)) => !questions.is_the_same_call(old, step),
                Some(Step::AskMeFirst(_) | Step::If(_) | Step::Wait(_) | Step::Stop(_)) => true,
                None => false,
            }
    };
    now.does()
        .filter(|(_, step)| !took_a_name(step))
        .map(|(row, step)| {
            let same = each
                .iter()
                .filter(|(old, _)| questions.is_the_same_call(old, step));
            let mut rows: Vec<usize> = same.flat_map(|(_, rows)| rows).copied().collect();
            rows.sort_unstable();
            (row, rows)
        })
        .collect()
}

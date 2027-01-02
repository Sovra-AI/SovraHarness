//! What the person is told before they share something by hand with people who may not
//! have seen what it was written with. It stays their decision: nothing here refuses.

use crate::ChatMessage;
use crate::group::{GroupId, OpHash, PersonId, Space};

use super::{FromGroup, SeenBy};

/// Whom the person chose to share something with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShareTo {
    pub group: GroupId,
    pub who: Who,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Who {
    Everyone,
    Circle(OpHash),
    Person(PersonId),
}

impl Who {
    /// The people of `space` beside `me`. `None` when nobody else is in it.
    pub fn of(space: Space, me: &PersonId) -> Option<Self> {
        match space {
            Space::Group => Some(Self::Everyone),
            Space::Department { id } => Some(Self::Circle(id)),
            Space::Pair { .. } => space.other(me).map(Self::Person),
        }
    }
}

impl ShareTo {
    /// Whether all of them have seen the words that something with this mark can hold.
    /// What has no mark holds no group's words.
    pub fn have_seen(self, from: Option<FromGroup>) -> bool {
        from.is_none_or(|from| {
            from.group == self.group
                && match from.seen_by {
                    SeenBy::Everyone | SeenBy::Only(Space::Group) => true,
                    SeenBy::Only(Space::Department { id }) => self.who == Who::Circle(id),
                    SeenBy::Only(Space::Pair { people }) => {
                        matches!(self.who, Who::Person(person) if people.contains(&person))
                    }
                    SeenBy::Me => false,
                }
        })
    }

    /// What it was written with and who has not seen that, to go on after "This was".
    /// `name` is what these people are called on screen, and `groups` are the names of
    /// this computer's groups. `None` when they have seen it.
    pub fn have_not_seen<'a>(
        self,
        from: Option<FromGroup>,
        name: &str,
        groups: impl IntoIterator<Item = (GroupId, &'a str)>,
    ) -> Option<String> {
        let from = from.filter(|from| !self.have_seen(Some(*from)))?;
        let its_name = (groups.into_iter())
            .find(|(group, _)| *group == from.group)
            .map_or("another group", |(_, name)| name);
        Some(match (from.group == self.group, self.who) {
            (true, Who::Everyone) => format!(
                "written with what only some people in {name} have seen. Everyone there would \
                 see this."
            ),
            (true, Who::Circle(_) | Who::Person(_)) => format!(
                "written with what only some people in {its_name} have seen. {name} may not \
                 have seen that."
            ),
            (false, Who::Everyone) => {
                format!("written with what {its_name} shares. {name} has not seen that.")
            }
            // The same person can be in both groups.
            (false, Who::Circle(_) | Who::Person(_)) => {
                format!("written with what {its_name} shares. {name} may not have seen that.")
            }
        })
    }
}

/// Every mark in a chat, once each, for whoever gets the whole of it.
pub fn marks_in(messages: &[ChatMessage]) -> Vec<FromGroup> {
    let mut marks = Vec::new();
    for from in messages.iter().filter_map(|message| message.from_group()) {
        if !marks.contains(&from) {
            marks.push(from);
        }
    }
    marks
}

#[cfg(test)]
mod tests {
    use super::*;

    const FAMILY: GroupId = GroupId([1; 32]);
    const WORK: GroupId = GroupId([2; 32]);
    const MUM: PersonId = PersonId([10; 32]);
    const DAD: PersonId = PersonId([20; 32]);
    const ANNA: PersonId = PersonId([30; 32]);
    const PARENTS: OpHash = OpHash([40; 32]);
    const COOKS: OpHash = OpHash([50; 32]);

    fn familys(seen_by: SeenBy) -> FromGroup {
        FromGroup {
            group: FAMILY,
            seen_by,
        }
    }

    fn in_family(who: Who) -> ShareTo {
        ShareTo { group: FAMILY, who }
    }

    #[test]
    fn only_those_who_have_seen_all_of_it_have_seen_it() {
        let mum_and_dad = SeenBy::Only(Space::pair(MUM, DAD));
        let parents = SeenBy::Only(Space::Department { id: PARENTS });
        let everybody = [
            Who::Everyone,
            Who::Circle(PARENTS),
            Who::Circle(COOKS),
            Who::Person(DAD),
            Who::Person(ANNA),
        ];
        for (seen_by, have) in [
            (SeenBy::Everyone, everybody.to_vec()),
            (parents, vec![Who::Circle(PARENTS)]),
            (mum_and_dad, vec![Who::Person(DAD)]),
            (SeenBy::Me, Vec::new()),
        ] {
            for who in everybody {
                assert!(in_family(who).have_seen(None));
                assert_eq!(
                    in_family(who).have_seen(Some(familys(seen_by))),
                    have.contains(&who),
                    "{seen_by:?} {who:?}"
                );
                let to = ShareTo { group: WORK, who };
                assert!(!to.have_seen(Some(familys(seen_by))), "{seen_by:?} {who:?}");
            }
        }
    }

    #[test]
    fn the_reason_names_who_has_not_seen_what() {
        let groups = [(FAMILY, "Family"), (WORK, "Work")];
        let to_work = ShareTo {
            group: WORK,
            who: Who::Everyone,
        };
        let all = Some(familys(SeenBy::Everyone));
        assert_eq!(
            to_work.have_not_seen(all, "Work", groups).as_deref(),
            Some("written with what Family shares. Work has not seen that.")
        );
        // A group this computer left, or one Sovra never knew.
        for lost in [familys(SeenBy::Me), FromGroup::unknown("chat-1")] {
            assert_eq!(
                to_work
                    .have_not_seen(Some(lost), "Work", [(WORK, "Work")])
                    .as_deref(),
                Some("written with what another group shares. Work has not seen that.")
            );
        }
        let boss = ShareTo {
            who: Who::Person(ANNA),
            ..to_work
        };
        assert_eq!(
            boss.have_not_seen(all, "Anna", groups).as_deref(),
            Some("written with what Family shares. Anna may not have seen that.")
        );
        let few = Some(familys(SeenBy::Only(Space::pair(MUM, DAD))));
        assert_eq!(
            in_family(Who::Everyone)
                .have_not_seen(few, "Family", groups)
                .as_deref(),
            Some(
                "written with what only some people in Family have seen. Everyone there would \
                 see this."
            )
        );
        assert_eq!(
            in_family(Who::Circle(COOKS))
                .have_not_seen(few, "Cooks", groups)
                .as_deref(),
            Some(
                "written with what only some people in Family have seen. Cooks may not have \
                 seen that."
            )
        );
        for seen in [None, all] {
            let words = in_family(Who::Everyone).have_not_seen(seen, "Family", groups);
            assert_eq!(words, None);
        }
    }

    #[test]
    fn a_shared_copy_keeps_its_people() {
        let circle = Space::Department { id: PARENTS };
        assert_eq!(Who::of(Space::Group, &MUM), Some(Who::Everyone));
        assert_eq!(Who::of(circle, &MUM), Some(Who::Circle(PARENTS)));
        assert_eq!(Who::of(Space::pair(MUM, DAD), &MUM), Some(Who::Person(DAD)));
        assert_eq!(Who::of(Space::pair(MUM, MUM), &MUM), None);
    }
}

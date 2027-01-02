//! Every command about a group says which one. Dad is in Family and in Work, and Work is
//! on his screen. What is not clear goes to nobody.

use sovra_core::artifacts::ArtifactKind;
use sovra_core::group::{GroupId, OpHash, PersonId, Space};

use super::training_two_groups::TwoGroups;
use super::*;

const PRIVATE: &str = "The party for Mum is a surprise";

fn note(text: &str, with: Option<PersonId>) -> GroupCommand {
    GroupCommand::Share {
        text: text.into(),
        about: Vec::new(),
        with,
    }
}

fn has(details: &[SharedDetail], words: &str) -> bool {
    details.iter().any(|detail| detail.text.contains(words))
}

/// Whether something was shared, once the computer says how it went.
fn shared_or_refused(event: &GroupEvent) -> Option<bool> {
    match event {
        GroupEvent::Shared { .. } => Some(true),
        GroupEvent::Problem(_) => Some(false),
        _ => None,
    }
}

/// Dad's next words reach `reader`, and until then it hears nothing of the private ones.
async fn hears_only_the_next_note(dad: &Computer, group: GroupId, reader: &Computer, next: &str) {
    dad.send(in_group(group, note(next, None)));
    let heard = reader.knowledge(|details| has(details, next)).await;
    assert!(!has(&heard, PRIVATE), "{heard:?}");
    reader.send(GroupCommand::Load);
    let shared = reader.artifacts(|_| true).await;
    assert!(
        shared.iter().all(|one| !one.content.contains(PRIVATE)),
        "{shared:?}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn in_two_groups_a_command_that_names_none_does_nothing() {
    let two = TwoGroups::start(171).await;
    for command in [
        note(PRIVATE, None),
        invite("Somebody"),
        GroupCommand::Rename {
            name: PRIVATE.into(),
        },
        GroupCommand::Leave,
    ] {
        let told = format!("{command:?}");
        two.dad.send(command);
        let problem = two.dad.problem().await;
        assert!(
            problem.message().contains("more than one group"),
            "{told}: {problem:?}"
        );
    }
    hears_only_the_next_note(&two.dad, two.work, &two.boss, "The office opens at eight").await;
    hears_only_the_next_note(&two.dad, two.family, &two.mum, "Dinner is at seven").await;
    two.boss.send(GroupCommand::Load);
    let work = two.boss.roster(|_| true).await;
    assert_eq!(work.name, "Work");
    assert!(work.admits(&two.dad.device));
}

/// The commands that the page sends by name do their work in that group, whichever one is
/// on the screen.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_named_command_does_its_work_in_its_group_while_another_is_on_screen() {
    let two = TwoGroups::start(175).await;
    two.dad
        .send(in_group(two.family, note("The plumber is Kim", None)));
    let said = (two.mum)
        .knowledge(|details| has(details, "The plumber is Kim"))
        .await;
    let detail = said
        .iter()
        .find(|detail| detail.text == "The plumber is Kim")
        .expect("heard")
        .id;
    two.dad.send(in_group(
        two.family,
        GroupCommand::Correct {
            details: vec![detail],
            text: "The plumber is Sam".into(),
        },
    ));
    let said = (two.mum)
        .knowledge(|details| has(details, "The plumber is Sam"))
        .await;
    let detail = said
        .iter()
        .find(|detail| detail.text == "The plumber is Sam")
        .expect("heard")
        .id;
    two.dad
        .send(in_group(two.family, GroupCommand::Withdraw { detail }));
    (two.mum)
        .knowledge(|details| details.iter().any(|one| one.id == detail && !one.usable()))
        .await;
    two.boss.send(GroupCommand::Load);
    let work = two.boss.knowledge(|_| true).await;
    assert!(!has(&work, "plumber"), "{work:?}");
}

/// What is said about something goes to the people who have it. When it is not here, or
/// somebody is not in the group, nobody can tell who that is.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn words_about_what_is_not_here_reach_nobody() {
    let two = TwoGroups::start(179).await;
    let gone = OpHash([9; 32]);
    let new_version = |before: OpHash, space: Option<Space>| GroupCommand::ShareArtifact {
        title: "Party".into(),
        kind: ArtifactKind::Document,
        language: String::new(),
        content: PRIVATE.into(),
        new_version_of: Some(before),
        local_id: "party".into(),
        with: None,
        space,
        request_id: None,
    };
    two.mum.send(GroupCommand::Load);
    let family = two.mum.roster(|state| state.admits(&two.dad.device)).await;
    let dad = family.owner_of(&two.dad.device).expect("Dad").person;
    let mum = family.owner_of(&two.mum.device).expect("Mum").person;

    // Everyone in Family has this one.
    two.dad.send(in_group(
        two.family,
        GroupCommand::ShareArtifact {
            title: "List".into(),
            kind: ArtifactKind::Document,
            language: String::new(),
            content: "Milk".into(),
            new_version_of: None,
            local_id: "list".into(),
            with: None,
            space: None,
            request_id: None,
        },
    ));
    let shared = (two.mum)
        .artifacts(|all| all.iter().any(|one| one.title == "List"))
        .await;
    let for_everyone = shared[0].id;
    two.dad
        .send(in_group(two.family, note("Milk is at the corner", None)));
    let said = (two.mum)
        .knowledge(|details| has(details, "Milk is at the corner"))
        .await;

    // What Dad hears from here on is about the commands below.
    for _ in 0..2 {
        two.dad.wait(|event| shared_or_refused(&event)).await;
    }
    let mut went_out = Vec::new();
    for command in [
        GroupCommand::Correct {
            details: vec![gone],
            text: PRIVATE.into(),
        },
        GroupCommand::Correct {
            details: vec![said[0].id, gone],
            text: PRIVATE.into(),
        },
        GroupCommand::Correct {
            details: Vec::new(),
            text: PRIVATE.into(),
        },
        new_version(gone, None),
        new_version(gone, Some(Space::Group)),
        // Everyone has the version before, and this one is for Mum alone.
        new_version(for_everyone, Some(Space::pair(dad, mum))),
        note(PRIVATE, Some(dad)),
        note(PRIVATE, Some(PersonId([9; 32]))),
        GroupCommand::Withdraw { detail: gone },
    ] {
        let told = format!("{command:?}");
        two.dad.send(in_group(two.family, command));
        if two.dad.wait(|event| shared_or_refused(&event)).await {
            went_out.push(told);
        }
    }
    assert!(went_out.is_empty(), "{went_out:#?}");
    hears_only_the_next_note(&two.dad, two.family, &two.mum, "Dinner is at seven").await;
}

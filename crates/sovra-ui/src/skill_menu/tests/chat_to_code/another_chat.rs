//! What the message box passes on to another chat. Words that nobody typed are not the
//! person's own there either, and they never go to a chat of another group.

use super::*;
use sovra_core::group::{GroupId, Space};
use sovra_core::projects::SharedPlace;

const WORK: GroupId = GroupId([2; 32]);

/// What a message holds: its words, whose they can be, and whether they were typed.
type Said = (String, Option<FromGroup>, bool);

fn as_it_was(words: &str, typed: bool) -> Said {
    let from = (!typed).then(family);
    (words.into(), from, typed)
}

impl Desk {
    /// Projects called Garden, for `group` when there is one, and a chat that is in none.
    fn with_a_project(group: Option<GroupId>, cx: &mut TestAppContext) -> Self {
        let desk = Self::new(cx);
        desk.with(cx, |shell, _, _| {
            let projects = &mut shell.state.projects;
            projects.loaded = true;
            let now = sovra_core::Timestamp(1);
            projects.book.create("garden", "Garden", now).unwrap();
            if let Some(group) = group {
                let place = SharedPlace::new(group, Space::Group, "uid");
                projects
                    .book
                    .add_shared_place("garden", place, now)
                    .unwrap();
            }
        });
        desk
    }

    /// The box holds `held`, and a screen that Family's notes went into wrote `words` of it.
    fn holds(&self, held: &str, words: &str, typed: bool, cx: &mut TestAppContext) {
        self.with(cx, |shell, window, cx| {
            shell.fill_composer_draft(held, window, cx);
            if !typed {
                shell.state.put_in_the_box(words, Some(family()));
                shell.put_not_typed(vec![words.into()]);
            }
        });
    }

    fn sends(&self, cx: &mut TestAppContext) {
        self.with(cx, Shell::submit_composer);
    }

    fn held(&self, cx: &mut TestAppContext) -> String {
        self.with(cx, |shell, _, cx| shell.draft_in_the_box(cx))
    }

    fn notice(&self, cx: &mut TestAppContext) -> String {
        self.with(cx, |shell, _, _| {
            shell.skill_menu.notice.clone().unwrap_or_default()
        })
    }

    fn last(&self, cx: &mut TestAppContext) -> Option<Said> {
        self.with(cx, |shell, _, _| {
            let last = shell.state.messages.last()?;
            Some((last.text.clone(), last.words_from(), last.typed))
        })
    }

    /// Nothing was sent anywhere, and the words wait where they were.
    fn stayed(&self, chat: &str, held: &str, cx: &mut TestAppContext) {
        assert_eq!(self.chat(cx), chat);
        assert_eq!(self.held(cx), held, "nothing is lost");
        let notice = self.notice(cx);
        assert!(notice.contains("another group"), "{notice:?}");
        let prompts = |command: &Command| matches!(command, Command::RunPrompt { .. });
        assert!(!self.asked().iter().any(prompts));
    }
}

#[gpui_kit::test]
fn a_question_for_a_project_goes_there_as_what_it_was(cx: &mut TestAppContext) {
    for group in [None, Some(family().group), Some(WORK)] {
        for typed in [true, false] {
            let desk = Desk::with_a_project(group, cx);
            let (chat, held) = (desk.chat(cx), format!("@Garden {SECRET}"));
            // The screen wrote the name of the project, too.
            desk.holds(&held, &held, typed, cx);
            desk.asked();
            desk.sends(cx);
            if group == Some(WORK) && !typed {
                desk.stayed(&chat, &held, cx);
                // Written anew it is the person's.
                desk.holds("", "", true, cx);
                desk.holds(&held, &held, true, cx);
                desk.sends(cx);
                assert_eq!(desk.last(cx), Some(as_it_was(SECRET, true)));
                continue;
            }
            assert_ne!(desk.chat(cx), chat, "{group:?}");
            assert_eq!(desk.last(cx), Some(as_it_was(SECRET, typed)), "{group:?}");
        }
    }
}

/// An answer for Family wrote the words, and the phone sends what the box holds.
#[gpui_kit::test]
fn a_phone_hears_why_words_of_one_group_do_not_go_to_a_project_of_another(cx: &mut TestAppContext) {
    let desk = Desk::with_a_project(Some(WORK), cx);
    desk.said(("Hello", true), Some(family()), ("Hello.", Vec::new()), cx);
    let (chat, held) = (desk.chat(cx), format!("@Garden {SECRET}"));
    desk.with(cx, |shell, window, cx| {
        shell.fill_composer_draft(&held, window, cx);
        shell.put_not_typed(vec![SECRET.into()]);
    });
    desk.asked();
    let (_, hears) = desk.with(cx, |shell, window, cx| {
        shell.submit_phone_chat(&held, window, cx)
    });
    let Some(crate::remote_control_view::PhoneHears::NotTaken(why)) = hears else {
        panic!("the phone is told nothing");
    };
    assert!(why.contains("another group"), "{why}");
    desk.stayed(&chat, &held, cx);
}

/// Both parts stand in the project's box for one more look.
#[gpui_kit::test]
fn beside_a_draft_of_the_project_the_words_keep_their_mark(cx: &mut TestAppContext) {
    let desk = Desk::with_a_project(None, cx);
    desk.with(cx, |shell, window, cx| {
        assert!(shell.start_project_chat("garden", window, cx));
        shell.fill_composer_draft("Dear Sam", window, cx);
    });
    desk.with(cx, Shell::open_regular_chat);
    desk.holds(&format!("@Garden {SECRET}"), SECRET, false, cx);
    desk.sends(cx);
    let both = format!("Dear Sam\n{SECRET}");
    assert_eq!(desk.held(cx), both);
    desk.sends(cx);
    assert_eq!(desk.last(cx), Some(as_it_was(&both, false)));
}

/// A chat with files plans no workflow, so the request goes to a new chat.
#[gpui_kit::test]
fn a_workflow_asked_for_beside_files_keeps_whose_words_it_has(cx: &mut TestAppContext) {
    for (group, typed) in [
        (None, true),
        (None, false),
        (Some(WORK), true),
        (Some(WORK), false),
    ] {
        let desk = Desk::with_a_project(group, cx);
        desk.with(cx, |shell, window, cx| {
            if group.is_some() {
                assert!(shell.start_project_chat("garden", window, cx));
            }
            shell.state.submit_prompt("What does this say?");
            let asked = shell.state.messages.last_mut().expect("it is sent");
            asked.attachments = vec![sovra_core::files::Attachment {
                id: "file-1".into(),
                name: "invoice.pdf".into(),
                mime_type: "application/pdf".into(),
                size_bytes: 10,
                purpose: sovra_core::files::ModelPurpose::Documents,
                sections: 1,
                note: None,
                thumbnail: Vec::new(),
            }];
        });
        let (chat, held) = (desk.chat(cx), format!("/workflows {SECRET}"));
        desk.holds(&held, SECRET, typed, cx);
        desk.asked();
        desk.sends(cx);
        if group.is_some() && !typed {
            desk.stayed(&chat, &held, cx);
            continue;
        }
        assert_ne!(desk.chat(cx), chat);
        assert_eq!(desk.last(cx), Some(as_it_was(&held, typed)), "{group:?}");
    }
}

/// The box goes along to the new chat, and the person sends it from there.
#[gpui_kit::test]
fn a_new_chat_with_helpers_is_told_what_nobody_typed(cx: &mut TestAppContext) {
    for way in ["button", "page", "/team "] {
        for typed in [true, false] {
            let desk = Desk::new(cx);
            desk.said(("Hello", true), None, ("Hello.", Vec::new()), cx);
            let (chat, shortcut) = (desk.chat(cx), way.strip_prefix('/').is_some());
            let held = format!("{}{SECRET}", if shortcut { way } else { "" });
            desk.holds(&held, &held, typed, cx);
            match way {
                "button" => {
                    desk.with(cx, |shell, _, _| shell.chat.composer_options_open = true);
                    desk.click("composer-team-mode", cx);
                }
                "page" => desk.with(cx, |shell, window, cx| {
                    shell.select_tab(NavTab::Team, cx);
                    let everyone = crate::team_view::AskTeam {
                        member: None,
                        room: None,
                    };
                    shell.ask_team(&everyone, window, cx);
                }),
                _ => desk.sends(cx),
            }
            assert_ne!(desk.chat(cx), chat, "{way}");
            assert_eq!(desk.held(cx), SECRET, "{way}");
            desk.sends(cx);
            assert_eq!(desk.last(cx), Some(as_it_was(SECRET, typed)), "{way}");
        }
    }
}

/// A project that is opened on its page has an empty chat, which becomes the project's with
/// the first message. What was chosen for it is for that message.
#[gpui_kit::test]
fn the_first_message_in_a_project_stays_in_the_chat_it_was_written_in(cx: &mut TestAppContext) {
    for typed in [true, false] {
        let desk = Desk::with_a_project(Some(family().group), cx);
        desk.with(cx, |shell, _, cx| {
            shell.state.projects.open = Some("garden".into());
            shell.select_tab(NavTab::Projects, cx);
        });
        let chat = desk.chat(cx);
        desk.with(cx, |shell, _, _| {
            assert!(shell.state.choose_chat_group(None));
        });
        desk.holds(SECRET, SECRET, typed, cx);
        desk.sends(cx);
        assert_eq!(desk.chat(cx), chat);
        assert_eq!(desk.last(cx), Some(as_it_was(SECRET, typed)));
        let chosen = desk.with(cx, |shell, _, _| {
            let thread = shell.state.active_thread().expect("a chat is open");
            thread.chat_for
        });
        assert_eq!(chosen, sovra_core::chat_group::ChatFor::JustMe);
    }
}

/// Sovra writes the message anew for a shortcut that names a project.
#[gpui_kit::test]
fn a_note_for_a_project_goes_there_as_what_it_was(cx: &mut TestAppContext) {
    for group in [None, Some(WORK)] {
        for typed in [true, false] {
            let desk = Desk::with_a_project(group, cx);
            let (chat, theirs) = (desk.chat(cx), format!("@Garden {SECRET}"));
            desk.holds(&format!("/note {theirs}"), &theirs, typed, cx);
            desk.asked();
            desk.sends(cx);
            let note = format!("Add note {SECRET}");
            if group.is_some() && !typed {
                desk.stayed(&chat, &format!("@project Garden: {note}"), cx);
            } else {
                assert_ne!(desk.chat(cx), chat);
                assert_eq!(desk.last(cx), Some(as_it_was(&note, typed)), "{group:?}");
            }
        }
    }
}

//! What a chat passes on to Code. The folder is chosen there and can be for another group,
//! so what an answer holds of a group stays in the chat.

mod another_chat;

use super::*;
use sovra_core::chat_group::{ChatGroupEvent, FromGroup, SeenBy};
use sovra_core::code::entry::CodeOffer;
use sovra_core::code::{CodeCommand, CodeEvent, CodeSessionSummary, PermissionMode};
use sovra_core::project_prep::{Outcome, Response};
use sovra_core::{AgUiWidget, Event};

/// What the AI wrote in an answer for Family.
const SECRET: &str = "Mum is allergic to bees";
const TYPED: &str = "Sort out something that shows whose turn it is for the washing up";
const PREPARED: &str = "Find the site folder, then build a page called chores";

fn family() -> FromGroup {
    FromGroup {
        group: sovra_core::group::GroupId([1; 32]),
        seen_by: SeenBy::Everyone,
    }
}

struct Desk {
    shell: Entity<Shell>,
    window: WindowHandle<Root>,
    commands: async_channel::Receiver<Command>,
    events: async_channel::Sender<Event>,
    /// The name Code asked a folder for.
    folder_name: std::cell::RefCell<Option<String>>,
}

impl Desk {
    fn new(cx: &mut TestAppContext) -> Self {
        Self::of_size((1600., 1200.), 100, cx)
    }

    fn of_size((width, height): (f32, f32), scale: u16, cx: &mut TestAppContext) -> Self {
        let (client, commands, events) = Client::loopback();
        cx.update(|cx| {
            crate::init(client, cx);
            design::set_interface_scale(InterfaceScale::from_percent(scale), cx);
        });
        let (shell, window) = open(cx, viewport(width, height));
        Self {
            shell,
            window,
            commands,
            events,
            folder_name: std::cell::RefCell::default(),
        }
    }

    /// Everything that was asked of the runtime since the last time.
    fn asked(&self) -> Vec<Command> {
        let asked = sent(&self.commands);
        for command in &asked {
            if let Command::Code(CodeCommand::SuggestFolder { name }) = command {
                self.folder_name.replace(Some(name.clone()));
            }
        }
        asked
    }

    fn with<T>(
        &self,
        cx: &mut TestAppContext,
        act: impl FnOnce(&mut Shell, &mut Window, &mut Context<Shell>) -> T,
    ) -> T {
        let shell = self.shell.clone();
        let done = cx
            .update_window(self.window.into(), |_, window, cx| {
                shell.update(cx, |shell, cx| act(shell, window, cx))
            })
            .unwrap();
        self.settle(cx);
        done
    }

    fn settle(&self, cx: &mut TestAppContext) {
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(16));
        cx.run_until_parked();
        cx.update_window(self.window.into(), |_, window, cx| window.render_frame(cx))
            .unwrap();
        cx.run_until_parked();
    }

    fn deliver(&self, event: Event, cx: &mut TestAppContext) {
        self.events.send_blocking(event).unwrap();
        self.settle(cx);
    }

    fn click(&self, id: impl Into<gpui_kit::ElementId>, cx: &mut TestAppContext) {
        let id = id.into();
        cx.update_window(self.window.into(), |_, window, cx| {
            window.click(id, cx);
        })
        .unwrap();
        self.settle(cx);
    }

    /// What is read out for `id`, when it is there.
    fn label(&self, id: &'static str, cx: &mut TestAppContext) -> Option<String> {
        cx.update_window(self.window.into(), |_, window, _| {
            window
                .try_find(id)
                .map(|found| found.label().unwrap_or_default().to_owned())
        })
        .unwrap()
    }

    /// A message and its answer, for `from`.
    fn said(
        &self,
        (words, typed): (&str, bool),
        from: Option<FromGroup>,
        answer: (&str, Vec<AgUiWidget>),
        cx: &mut TestAppContext,
    ) {
        self.with(cx, |shell, _, _| {
            let state = &mut shell.state;
            let before = state.typing(typed);
            state.submit_prompt(words);
            state.typing(before);
        });
        let session_id = self.chat(cx);
        if let Some(from) = from {
            let using = ChatGroupEvent::Using {
                session_id: session_id.clone(),
                message: None,
                from,
            };
            self.deliver(Event::ChatGroup(using), cx);
        }
        let (text, cards) = answer;
        self.deliver(
            Event::AgentChunk {
                session_id: session_id.clone(),
                text: text.into(),
            },
            cx,
        );
        for widget in cards {
            self.deliver(
                Event::AgUiSurface {
                    session_id: session_id.clone(),
                    widget,
                },
                cx,
            );
        }
        self.deliver(Event::AgentCompleted { session_id }, cx);
    }

    fn chat(&self, cx: &mut TestAppContext) -> String {
        cx.update(|cx| self.shell.read(cx).state.session_id.clone())
    }

    fn tab(&self, cx: &mut TestAppContext) -> NavTab {
        cx.update(|cx| self.shell.read(cx).state.active_tab)
    }

    /// Takes the folder that the Start page suggests, and gives back what Code then does.
    fn chooses_a_folder(&self, cx: &mut TestAppContext) -> Vec<CodeCommand> {
        self.deliver(
            Event::Code(CodeEvent::Loaded {
                sessions: Vec::new(),
                sandboxed: false,
            }),
            cx,
        );
        self.asked();
        let name = self.folder_name.take().expect("a folder is suggested");
        let folder = "/projects/new".into();
        self.deliver(Event::Code(CodeEvent::FolderSuggested { name, folder }), cx);
        self.click("code-start-here", cx);
        self.asked();
        let session = CodeSessionSummary {
            feature: None,
            last_active: None,
            number: None,
            thinking: sovra_core::ai_tiers::ThinkingLevel::default(),
            engine: None,
            agent: None,
            id: "new".into(),
            title: "New".into(),
            folder: "/projects/new".into(),
            mode: PermissionMode::Manual,
            model: None,
            draft: String::new(),
            archived: false,
            device: None,
            language: None,
            worktree_root: None,
            project: None,
            surface: sovra_core::code::Surface::Transcript,
        };
        self.deliver(Event::Code(CodeEvent::Opened(session)), cx);
        self.asked()
            .into_iter()
            .filter_map(|command| match command {
                Command::Code(
                    command @ (CodeCommand::Send { .. }
                    | CodeCommand::Queue { .. }
                    | CodeCommand::Shell { .. }
                    | CodeCommand::RunSlash { .. }
                    | CodeCommand::Goal { .. }),
                ) => Some(command),
                _ => None,
            })
            .collect()
    }
}

fn asks(prompt: &str) -> Vec<CodeCommand> {
    vec![CodeCommand::Send {
        session_id: "new".into(),
        prompt: prompt.into(),
    }]
}

fn offer(request: &str) -> AgUiWidget {
    AgUiWidget::CodeOffer(CodeOffer {
        request: request.into(),
        board: None,
    })
}

fn code() -> AgUiWidget {
    AgUiWidget::CodeWriting {
        language: "html".into(),
        content: "<p>Chores</p>".into(),
        artifact_id: None,
    }
}

#[gpui_kit::test]
fn a_prepared_project_is_given_what_the_person_typed_and_no_answer_for_a_group(
    cx: &mut TestAppContext,
) {
    for (from, all_of_it) in [(None, true), (Some(family()), false)] {
        let desk = Desk::new(cx);
        desk.said(("Use large text", true), from, (SECRET, Vec::new()), cx);
        desk.with(cx, |shell, window, cx| {
            shell.fill_composer_draft(PREPARED, window, cx);
            shell.submit_composer(window, cx);
        });
        for outcome in [
            Outcome::Folders(vec!["/home/ada/site".into()]),
            Outcome::Ready {
                folder: "/home/ada/site/chores".into(),
                notes: String::new(),
            },
        ] {
            let mut asked = (desk.asked().into_iter()).filter_map(|command| match command {
                Command::PrepareProject(request) => Some(request.id),
                _ => None,
            });
            let id = asked.next_back().expect("a step is asked for");
            let result = Ok(outcome);
            desk.deliver(Event::ProjectPrepared(Response { id, result }), cx);
        }
        assert_eq!(desk.tab(cx), NavTab::Code);
        desk.click("code-new-agent-start", cx);
        let started = (desk.asked().into_iter()).find_map(|command| match command {
            Command::Code(CodeCommand::StartAgent(start)) => Some(start.prompt),
            _ => None,
        });
        let brief = started.expect("it starts");
        assert!(brief.starts_with(PREPARED), "{brief}");
        assert!(brief.contains("Use large text"), "{brief}");
        assert_eq!(brief.contains(SECRET), all_of_it, "{brief}");
        // The person reads it before they press Start.
        let says_so = brief.contains("not passed on");
        assert_eq!(says_so, !all_of_it, "{brief}");
    }
}

/// The AI writes the words of its offer, also when it says that they are the person's.
#[gpui_kit::test]
fn an_offer_from_an_answer_for_a_group_takes_only_the_persons_words(cx: &mut TestAppContext) {
    let offered = format!("A page for the washing up. {SECRET}");
    for (from, goes) in [(None, offered.as_str()), (Some(family()), TYPED)] {
        for pressed in [false, true] {
            let desk = Desk::new(cx);
            let cards = vec![offer(&offered)];
            desk.said((TYPED, true), from, ("I will open Code.", cards), cx);
            // Sovra takes the person along by itself.
            assert_eq!(desk.tab(cx), NavTab::Code);
            if pressed {
                desk.with(cx, |shell, _, cx| shell.select_tab(NavTab::Chat, cx));
                desk.with(cx, |shell, _, cx| {
                    shell
                        .code_view
                        .update(cx, crate::code_view::CodeView::start_empty);
                });
                desk.click(("code-offer-open", 10_usize), cx);
                assert_eq!(desk.tab(cx), NavTab::Code);
            }
            let waits = desk.label("code-carried", cx).expect("it says what waits");
            assert!(waits.contains(goes), "{waits}");
            let says_so = desk.label("code-carried-left-out", cx).is_some();
            assert_eq!(says_so, from.is_some());
            let asked = desk.asked();
            let names = |command: &Command| matches!(command, Command::Code(CodeCommand::SuggestFolder { name }) if name.contains("allergic") || name.contains("bees"));
            assert!(from.is_none() || !asked.iter().any(names), "{asked:?}");
            assert_eq!(desk.chooses_a_folder(cx), asks(goes));
        }
    }
}

/// An answer that only repeats what the person typed leaves nothing out.
#[gpui_kit::test]
fn an_offer_in_the_persons_own_words_goes_along_as_it_is(cx: &mut TestAppContext) {
    let desk = Desk::new(cx);
    let cards = vec![offer(TYPED)];
    desk.said((TYPED, true), Some(family()), ("Opening Code.", cards), cx);
    assert_eq!(desk.label("code-carried-left-out", cx), None);
    assert_eq!(desk.chooses_a_folder(cx), asks(TYPED));
}

#[gpui_kit::test]
fn continue_in_code_takes_no_button_of_an_answer_for_a_group(cx: &mut TestAppContext) {
    let button = format!("Write the page. {SECRET}");
    for (typed, from, goes) in [
        (true, Some(family()), Some(button.as_str())),
        (false, None, Some(button.as_str())),
        (false, Some(family()), None),
    ] {
        let desk = Desk::new(cx);
        // The answer before it has the button, as far as anybody can tell.
        desk.said(
            ("What is there to do?", true),
            from,
            ("This.", Vec::new()),
            cx,
        );
        desk.said((&button, typed), from, ("Here it is.", vec![code()]), cx);
        desk.click("code-continue-in-code", cx);
        assert_eq!(desk.tab(cx), NavTab::Code);
        let says_so = desk.label("code-carried-left-out", cx).is_some();
        assert_eq!(says_so, goes.is_none());
        let asked = goes.map(asks).unwrap_or_default();
        assert_eq!(desk.chooses_a_folder(cx), asked);
    }
}

/// Only what the person typed can run a command, a shortcut or a skill of theirs in Code.
#[gpui_kit::test]
fn words_that_nobody_typed_start_nothing_in_code(cx: &mut TestAppContext) {
    for (words, as_words) in [
        ("!touch x for @pay-bills", "`!touch` x for `@pay-bills`"),
        ("/goal tidy up", "`/goal` tidy up"),
        ("Use @pay-bills", "Use `@pay-bills`"),
    ] {
        // An offer, which the AI wrote.
        let desk = Desk::new(cx);
        desk.said((TYPED, true), None, ("Opening.", vec![offer(words)]), cx);
        assert_eq!(desk.chooses_a_folder(cx), asks(as_words));

        // A button.
        let desk = Desk::new(cx);
        desk.said((words, false), None, ("Here.", vec![code()]), cx);
        desk.click("code-continue-in-code", cx);
        assert_eq!(desk.chooses_a_folder(cx), asks(as_words));
    }
    // What they typed still does.
    let desk = Desk::new(cx);
    desk.said(("Use @pay-bills", true), None, ("Here.", vec![code()]), cx);
    desk.click("code-continue-in-code", cx);
    assert_eq!(desk.chooses_a_folder(cx), asks("Use @pay-bills"));
}

/// Words the AI wrote can also stand in the message box, for the person to send.
#[gpui_kit::test]
fn what_the_box_holds_of_a_group_is_not_sent_to_code(cx: &mut TestAppContext) {
    for (shortcut, with_shortcut) in [
        ("", false),
        ("/code ", false),
        ("/code ", true),
        ("/new-agent ", false),
        ("/code-init ", true),
    ] {
        let desk = Desk::new(cx);
        desk.said(("Hello", true), Some(family()), ("Hello.", Vec::new()), cx);
        let words = format!("Build a website that says {SECRET}");
        desk.with(cx, |shell, window, cx| {
            let held = format!("{shortcut}{words}");
            shell.fill_composer_draft(&held, window, cx);
            // The AI can have written the shortcut, too.
            shell.put_not_typed(vec![if with_shortcut { held } else { words.clone() }]);
        });
        desk.with(cx, Shell::submit_composer);
        let (tab, sent_on, held) = desk.with(cx, |shell, _, cx| {
            let last = shell
                .state
                .messages
                .iter()
                .rev()
                .find(|one| one.text == words);
            let held = shell.draft_in_the_box(cx);
            (
                shell.state.active_tab,
                last.and_then(|one| one.words_from()),
                held,
            )
        });
        assert_eq!(tab, NavTab::Chat, "{shortcut}");
        if shortcut.is_empty() {
            // It is a message like any other, for the group it was.
            assert_eq!(sent_on, Some(family()));
        } else {
            assert_eq!(held, format!("{shortcut}{words}"), "nothing is lost");
            let notice = desk.with(cx, |shell, _, _| shell.skill_menu.notice.clone());
            let says_so = (notice.as_ref()).is_some_and(|notice| notice.contains("group"));
            assert!(says_so, "{shortcut}{notice:?}");
        }
    }
}

/// A Pi card's **Build a project** takes the message box along: what was typed there, and
/// not what an answer for a group put there.
#[gpui_kit::test]
fn build_a_project_takes_only_typed_words_from_the_box(cx: &mut TestAppContext) {
    for typed in [true, false] {
        let desk = Desk::new(cx);
        desk.said(("Hello", true), Some(family()), ("Hello.", Vec::new()), cx);
        let words = format!("A lamp for the garden. {SECRET}");
        desk.with(cx, |shell, window, cx| {
            shell.fill_composer_draft(&words, window, cx);
            if !typed {
                shell.put_not_typed(vec![words.clone()]);
            }
        });
        let held = desk.with(cx, |shell, window, cx| {
            shell.build_on_chat_pi("garden-pi", "pi-5", window, cx);
            shell.draft_in_the_box(cx)
        });
        assert_eq!(desk.tab(cx), NavTab::Code);
        assert_eq!(held, if typed { "" } else { words.as_str() });
        let says_so = desk.label("code-carried-left-out", cx).is_some();
        assert_eq!(says_so, !typed);
        let asked = if typed { asks(&words) } else { Vec::new() };
        assert_eq!(desk.chooses_a_folder(cx), asked);
    }
}

#[gpui_kit::test]
fn what_was_left_out_is_read_in_any_window(cx: &mut TestAppContext) {
    for (size, scale) in [
        ((640., 420.), 100),
        ((2560., 1440.), 100),
        ((640., 420.), 200),
    ] {
        let desk = Desk::of_size(size, scale, cx);
        let cards = vec![offer(SECRET)];
        desk.said((TYPED, true), Some(family()), ("Opening.", cards), cx);
        cx.update_window(desk.window.into(), |_, window, _| {
            let pane = window.find("code-workspace-scroll").bounds();
            let line = window.find("code-carried-left-out").bounds();
            assert!(
                line.left() >= pane.left() && line.right() <= pane.right(),
                "{line:?} in {pane:?} at {scale}%"
            );
        })
        .unwrap();
    }
}

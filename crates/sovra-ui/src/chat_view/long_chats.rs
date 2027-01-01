//! What a long chat costs the window, counted and measured in tests.
//!
//! A person who goes on in the same chat for months has thousands of messages in it. What
//! one more word of a reply costs must not depend on that.

// Named `tests` so the styling check lets it open a window of a fixed size.
mod tests {
    use std::time::Duration;

    use gpui_kit::component::Root;
    // Only the measuring test focuses the message box, and it is built on Linux alone.
    #[cfg(target_os = "linux")]
    use gpui_kit::Focusable as _;
    use gpui_kit::{AppContext as _, Entity, TestAppContext, WindowHandle, px, size};
    use sovra_core::chat_media::{ChatMediaItem, ChatMediaKind, ChatMediaSource};
    use sovra_core::mcp::{McpEvent, McpState};
    use sovra_core::work::{StepKind, StepState, WorkActivity, WorkStep};
    use sovra_core::{
        AgUiEvent, AgUiWidget, ChatMessage, ChatThread, Command, Event, LiveActivity,
        ResponseModel, Timestamp,
    };
    use sovra_runtime::Client;

    use crate::shell::Shell;

    const LONG: &str = "long-chat";

    /// A chat of `count` messages as people have them: questions of a line or two, answers
    /// of some paragraphs, and among those code, tables and pictures.
    fn chat(id: &str, count: usize) -> ChatThread {
        let mut thread = ChatThread::new(id, Timestamp(1));
        thread.title = format!("The chat {id}");
        for at in 0..count {
            // The names Sovra gives them, which begin anew each time it is opened.
            let number = at + 1;
            let mut message = if at % 2 == 0 {
                ChatMessage::user(
                    format!("msg-user-{number}"),
                    format!(
                        "What about part {at} of the garden shed: does the roof need \
                         another layer, and is the wood I have enough for it?"
                    ),
                    "Yesterday",
                )
            } else {
                ChatMessage::assistant(
                    format!("msg-assistant-{number}"),
                    answer(at),
                    "Yesterday",
                    picture(at).into_iter().collect(),
                )
            };
            message.occurred_at = Some(Timestamp(1_000 + i64::try_from(at).unwrap()));
            thread.messages.push(message);
        }
        thread.refresh_summary(Timestamp(1_000));
        thread
    }

    fn answer(at: usize) -> String {
        let words = "The roof keeps the rain out as long as the boards overlap by a hand, and \
                     the felt goes on dry. Measure twice, and begin at the lower edge. ";
        let more = match at % 10 {
            3 => {
                "\n\n```python\ndef boards(width, cover):\n    whole = width // cover\n    \
                 return whole + 1\n\nprint(boards(240, 12))\n```\n"
            }
            7 => {
                "\n\n| Part | Length | Pieces |\n| --- | --- | --- |\n| Rafter | 240 cm | 6 |\n\
                 | Board | 300 cm | 21 |\n| Batten | 300 cm | 9 |\n"
            }
            _ => "\n\n- Cut the boards.\n- Lay the felt.\n- Nail the battens.\n",
        };
        format!("Part {at}. {}{more}\n{words}", words.repeat(3))
    }

    fn picture(at: usize) -> Option<AgUiWidget> {
        (at % 20 == 9).then(|| {
            AgUiWidget::MediaItem(ChatMediaItem {
                id: format!("picture-{at}"),
                title: "The shed".into(),
                file_name: "shed.png".into(),
                mime_type: "image/png".into(),
                media_kind: ChatMediaKind::Image,
                size_bytes: Some(120_000),
                duration_ms: None,
                language: None,
                preview_text: None,
                source: ChatMediaSource::Attachment {
                    chat_id: LONG.into(),
                    attachment_id: format!("file-{at}"),
                },
            })
        })
    }

    struct Bench {
        window: WindowHandle<Root>,
        shell: Entity<Shell>,
        commands: async_channel::Receiver<Command>,
        events: async_channel::Sender<Event>,
    }

    impl Bench {
        /// A window that has read back a chat of `count` messages and shows another one.
        fn with(count: usize, cx: &mut TestAppContext) -> Self {
            let (client, commands, events) = Client::loopback();
            cx.update(|cx| crate::init(client, cx));
            let mut shell = None;
            let window = cx.open_window(size(px(1100.), px(720.)), |window, cx| {
                let view = cx.new(|cx| Shell::new(0, window, cx));
                shell = Some(view.clone());
                Root::new(view, window, cx)
            });
            let bench = Self {
                window,
                shell: shell.expect("the window holds the shell"),
                commands,
                events,
            };
            bench.send(Event::Mcp(McpEvent::Loaded(McpState::default())), cx);
            let threads = vec![chat(LONG, count), chat("other-chat", 4)];
            bench.send(Event::ChatHistoryLoaded { threads }, cx);
            bench.sent();
            bench
        }

        fn open(&self, id: &str, cx: &mut TestAppContext) {
            self.shell
                .update(cx, |shell, cx| shell.select_thread(id, cx));
            cx.run_until_parked();
        }

        fn ask(&self, words: &str, cx: &mut TestAppContext) {
            cx.update_window(self.window.into(), |_, window, cx| {
                self.shell
                    .update(cx, |shell, cx| shell.send_prompt_text(words, window, cx));
            })
            .unwrap();
            self.send(
                Event::AgentResponseStarted {
                    session_id: LONG.into(),
                    model: ResponseModel {
                        model_id: "m".into(),
                        name: "Test".into(),
                        provider: "Here".into(),
                        route: None,
                    },
                },
                cx,
            );
        }

        fn send(&self, event: Event, cx: &mut TestAppContext) {
            self.events.send_blocking(event).unwrap();
            // Pieces of a reply wait for the next frame.
            cx.executor().advance_clock(Duration::from_millis(16));
            cx.run_until_parked();
        }

        fn piece(&self, at: usize, cx: &mut TestAppContext) {
            let text = match at % 24 {
                23 => ".\n\n".to_owned(),
                _ => format!(" word{at}"),
            };
            let session_id = LONG.into();
            self.send(Event::AgentChunk { session_id, text }, cx);
        }

        fn step(&self, at: usize, cx: &mut TestAppContext) {
            self.send(
                Event::AgUi {
                    session_id: LONG.into(),
                    event: AgUiEvent::ActivitySnapshot {
                        message_id: "work".into(),
                        activity: LiveActivity::Work(work(at)),
                    },
                },
                cx,
            );
        }

        #[cfg(target_os = "linux")]
        fn letter(&self, cx: &mut TestAppContext) {
            cx.simulate_keystrokes(self.window.into(), "a");
        }

        /// What the runtime was sent since this was last asked.
        fn sent(&self) -> Vec<Command> {
            std::iter::from_fn(|| self.commands.try_recv().ok()).collect()
        }
    }

    /// The record of steps after `at` of them. It holds the last twenty.
    fn work(at: usize) -> WorkActivity {
        WorkActivity {
            status: format!("Reading file {at}"),
            steps: (at.saturating_sub(20)..=at)
                .map(|step| WorkStep {
                    id: format!("step-{step}"),
                    helper: String::new(),
                    target: None,
                    kind: StepKind::Read,
                    label: format!("Reading file {step}"),
                    state: if step == at {
                        StepState::Running
                    } else {
                        StepState::Done
                    },
                    started_ms: 0,
                    finished_ms: None,
                })
                .collect(),
            hidden_steps: u32::try_from(at.saturating_sub(20)).unwrap(),
            ..WorkActivity::default()
        }
    }

    /// How many messages of `now` are held a second time, and not together with `before`.
    fn copied(before: &[ChatMessage], now: &[ChatMessage]) -> usize {
        let pairs = before.iter().zip(now);
        now.len() - pairs.filter(|(old, new)| old.is_shared_with(new)).count()
    }

    #[gpui_kit::test]
    fn what_is_saved_at_each_step_holds_the_earlier_messages_once(cx: &mut TestAppContext) {
        let bench = Bench::with(200, cx);
        bench.open(LONG, cx);
        bench.ask("And the door?", cx);
        bench.sent();
        let mut before: Option<Box<ChatThread>> = None;
        for at in 0..6 {
            bench.piece(at, cx);
            bench.step(at, cx);
            let mut saved = bench
                .sent()
                .into_iter()
                .filter_map(|command| match command {
                    Command::SaveChatStep { thread } => Some(thread),
                    _ => None,
                });
            let now = saved.next().expect("each step is saved");
            assert!(saved.next().is_none(), "a step is saved once");
            assert_eq!(now.messages.len(), 202);
            bench.shell.read_with(cx, |shell, _| {
                assert_eq!(
                    shell.state.messages, now.messages,
                    "the whole chat is saved"
                );
                assert_eq!(copied(&shell.state.messages, &now.messages), 0);
            });
            // Only the reply has changed since the step before.
            if let Some(before) = &before {
                let copies = copied(&before.messages, &now.messages);
                assert!(copies <= 1, "step {at} copied {copies} messages");
            }
            before = Some(now);
        }
    }

    /// The processor time this thread has used. In a test the window, the reading of
    /// Markdown and the letting go of what was sent all happen on it.
    #[cfg(target_os = "linux")]
    fn used() -> Duration {
        // The system brings its count up to date when the thread gives way.
        std::thread::yield_now();
        let line = std::fs::read_to_string("/proc/thread-self/schedstat").unwrap();
        let nanos = line.split(' ').next().unwrap().parse().unwrap();
        Duration::from_nanos(nanos)
    }

    #[cfg(target_os = "linux")]
    #[gpui_kit::test]
    #[ignore = "measures what one piece of a reply, a step and a key press cost in a long chat"]
    fn what_a_long_chat_costs(cx: &mut TestAppContext) {
        const PIECES: usize = 400;
        const STEPS: usize = 100;
        const LETTERS: usize = 60;
        let each =
            |cx: &mut TestAppContext, times: usize, act: &dyn Fn(usize, &mut TestAppContext)| {
                let before = used();
                for at in 0..times {
                    act(at, cx);
                }
                used().saturating_sub(before) / u32::try_from(times).unwrap()
            };
        println!(
            "messages | open | key | first message | piece | step | key while it replies | \
             piece, all read | about a workflow"
        );
        for count in [20, 200, 2_000] {
            let bench = Bench::with(count, cx);
            // Opening a chat the first time also warms what every chat uses.
            bench.open("other-chat", cx);
            let open = each(cx, 10, &|at, cx| {
                bench.open(if at % 2 == 0 { LONG } else { "other-chat" }, cx);
                bench.sent();
            });
            bench.open(LONG, cx);
            cx.update_window(bench.window.into(), |_, window, cx| {
                let handle = bench.shell.read(cx).composer_input.focus_handle(cx);
                handle.focus(window, cx);
            })
            .unwrap();
            cx.run_until_parked();
            let key = each(cx, LETTERS, &|_, cx| bench.letter(cx));
            let ask = each(cx, 1, &|_, cx| bench.ask("And the door?", cx));
            let piece = each(cx, PIECES, &|at, cx| {
                bench.piece(at, cx);
                bench.sent();
            });
            let step = each(cx, STEPS, &|at, cx| {
                bench.step(at, cx);
                bench.sent();
            });
            let busy = each(cx, LETTERS, &|_, cx| bench.letter(cx));
            // Someone who read all the way up has every message drawn once.
            bench
                .shell
                .update(cx, |shell, _| shell.chat.loaded_from = 0);
            bench.piece(0, cx);
            let read = each(cx, PIECES / 4, &|at, cx| {
                bench.piece(at, cx);
                bench.sent();
            });
            // Asked for each frame while a workflow is open beside the chat.
            let about = each(cx, 20, &|_, cx| {
                bench.shell.read_with(cx, |shell, _| {
                    std::hint::black_box(shell.state.can_be_about_a_workflow())
                });
            });
            println!(
                "{count} | {open:?} | {key:?} | {ask:?} | {piece:?} | {step:?} | {busy:?} | {read:?} | {about:?}"
            );
            cx.update_window(bench.window.into(), |_, window, _| window.remove_window())
                .unwrap();
        }
    }
}

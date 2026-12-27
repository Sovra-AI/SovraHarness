//! The one slot beside the chat. A screen an AI made, a workflow and the code
//! being written all sit there, and so does whatever comes next. The slot decides
//! which pane shows (the one the person asked for last), whether it sits beside
//! the chat or covers it, and where the keyboard is, so no pane carries docking
//! rules of its own.

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{
    AnyElement, App, Context, FocusHandle, InteractiveElement as _, IntoElement,
    ParentElement as _, Styled as _, TestSupportExt as _, Window, div,
};

use crate::design;
use crate::shell::Shell;

/// Names every pane once: the list makes the enum and the order the slot tries
/// them in, so a pane cannot be named without also taking its turn.
macro_rules! side_panes {
    ($($(#[$about:meta])* $pane:ident,)+) => {
        /// A pane that can sit beside the chat. Only one shows at a time: of those
        /// that are open and have something to show for the chat on screen, the
        /// one the person asked for last, and then the one named first.
        ///
        /// **Adding a pane takes two things and nothing else.** Name it in the
        /// list below, where its place is its turn. Then give it a function that
        /// returns a [`SidePaneView`] and call it from [`SidePane::view`], which
        /// the compiler asks for. Docking beside the chat in a window that is
        /// Large or wider, covering the chat in a smaller one, Full size, Close,
        /// Back to chat, one pane at a time and the keyboard following the pane in
        /// and out all come from the slot.
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub(crate) enum SidePane {
            $($(#[$about])* $pane,)+
        }

        impl SidePane {
            /// Every pane, the one that takes the slot first.
            const ALL: &[Self] = &[$(Self::$pane,)+];
        }
    };
}

side_panes! {
    /// A screen an AI made for this chat (`screen_pane.rs`).
    Screen,
    /// A workflow the person opened (`workflow_panel/pane.rs`).
    Workflow,
    /// The code the chat's latest reply is writing (`code_panel.rs`).
    Code,
}

impl SidePane {
    /// What this pane draws for the chat on screen, or `None` when it has nothing
    /// to show there. Each arm is one pane's own render function.
    fn view(self, shell: &Shell, cx: &mut Context<Shell>) -> Option<SidePaneView> {
        match self {
            Self::Screen => shell.render_screen(cx).map(SidePaneView::half),
            Self::Workflow => shell.render_workflow(cx).map(SidePaneView::rest),
            Self::Code => crate::code_panel::render(&shell.state, cx).map(SidePaneView::narrow),
        }
    }

    fn bit(self) -> u8 {
        1 << self as u8
    }
}

/// What a pane hands the slot: its content, and how much room it takes beside
/// the chat. Below Large every pane covers the chat, whatever it asks for here.
pub(crate) struct SidePaneView {
    body: AnyElement,
    room: Room,
}

#[derive(Clone, Copy)]
enum Room {
    /// Shares the room evenly with the chat.
    Half,
    /// In a window with room for it the chat keeps its reading width and the
    /// pane takes the rest, up to `workflow.pane_max_width`. In a smaller one
    /// it is [`Self::Half`].
    Rest,
    /// A fixed column of `layout.inspector_width`; the chat keeps the rest.
    Inspector,
}

impl SidePaneView {
    /// A pane that shares the room evenly with the chat.
    pub(crate) fn half(body: AnyElement) -> Self {
        Self {
            body,
            room: Room::Half,
        }
    }

    /// A pane that makes use of a very wide window.
    pub(crate) fn rest(body: AnyElement) -> Self {
        Self {
            body,
            room: Room::Rest,
        }
    }

    /// A pane that takes a narrow column and leaves the chat the rest.
    pub(crate) fn narrow(body: AnyElement) -> Self {
        Self {
            body,
            room: Room::Inspector,
        }
    }
}

/// How much of the chat can be seen with a pane open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum InWindow {
    /// Nothing: the pane covers it.
    NoChat,
    /// The pane sits beside a chat that keeps its least width.
    Chat,
    /// The chat keeps its whole reading width, and the pane has as much again.
    WholeChat,
}

impl InWindow {
    fn of(window: design::WidthClass, roomy: bool) -> Self {
        match (window.fits_side_pane(), roomy) {
            (false, _) => Self::NoChat,
            (true, false) => Self::Chat,
            (true, true) => Self::WholeChat,
        }
    }
}

/// Which pane is beside the chat and how it sits there.
pub(crate) struct SideSlot {
    /// The room the window has. The shell is the only view that reads the window,
    /// so it tells the slot before every frame.
    window: InWindow,
    /// Whether the pane this frame draws leaves the chat exactly that.
    chat_keeps_its_width: bool,
    /// Panes the person put away with Close or Back to chat, one bit each. A
    /// pane that is not put away shows as soon as it has something to show.
    closed: u8,
    /// The order the slot tries the panes in: the one the person asked for
    /// last comes first, so what they just opened is what they see. A pane
    /// that opens by itself keeps its place and never takes the slot from one
    /// the person opened.
    order: Vec<SidePane>,
    /// The pane made full size: it covers the chat it would sit beside.
    full: Option<SidePane>,
    /// The pane this frame draws, and whether it covers the chat.
    showing: Option<(SidePane, bool)>,
    /// The same for the frame before, so the keyboard follows a pane in and out.
    shown: Option<(SidePane, bool)>,
    /// The person asked for a pane since the last frame, so the keyboard goes to
    /// it even where it sits beside the chat.
    asked: bool,
    /// Holds the keyboard for the pane as a whole; Tab goes on to its controls.
    focus: FocusHandle,
}

impl SideSlot {
    /// `window` is the whole window's width class, which only the shell may read.
    pub(crate) fn new(window: design::WidthClass, cx: &mut App) -> Self {
        Self {
            window: InWindow::of(window, false),
            chat_keeps_its_width: false,
            closed: 0,
            order: SidePane::ALL.to_vec(),
            full: None,
            showing: None,
            shown: None,
            asked: false,
            focus: cx.focus_handle(),
        }
    }

    /// Tells the slot how wide the whole window is. Large or wider has room for a
    /// pane beside the sidebar and a chat that keeps `layout.content_min_width`;
    /// anything narrower has the pane cover the chat. `roomy` is whether a chat at
    /// its reading width and as much again fit beside the sidebar.
    pub(crate) fn fit(&mut self, window: design::WidthClass, roomy: bool) {
        self.window = InWindow::of(window, roomy);
    }

    /// Whether the chat is to keep its reading width beside this frame's pane.
    pub(crate) fn chat_keeps_its_width(&self) -> bool {
        self.chat_keeps_its_width
    }

    /// Whether a pane sits beside the chat in this window. A pane offers Full
    /// size only then: where it covers the chat it already has all the room.
    pub(crate) fn docked(&self) -> bool {
        self.window != InWindow::NoChat
    }

    /// Lets `pane` show again once it has something to show.
    pub(crate) fn open(&mut self, pane: SidePane) {
        self.closed &= !pane.bit();
    }

    /// Opens `pane` in front of any other, because of something the person did
    /// in the chat. Beside the chat the keyboard stays there.
    pub(crate) fn bring(&mut self, pane: SidePane) {
        self.open(pane);
        self.order.retain(|other| *other != pane);
        self.order.insert(0, pane);
    }

    /// Opens `pane` because the person asked for it, so it comes in front of
    /// any other pane and the keyboard goes to it.
    pub(crate) fn ask(&mut self, pane: SidePane) {
        self.bring(pane);
        self.asked = true;
    }

    /// Whether the keyboard is on the slot as a whole and not on a control
    /// inside the pane. A pane with keys of its own takes it from there.
    pub(crate) fn holds_keyboard_itself(&self, window: &Window) -> bool {
        self.focus.is_focused(window)
    }

    /// Close and Back to chat: puts `pane` away. It takes its full size with it.
    pub(crate) fn close(&mut self, pane: SidePane) {
        self.closed |= pane.bit();
        if self.full == Some(pane) {
            self.full = None;
        }
    }

    fn is_open(&self, pane: SidePane) -> bool {
        self.closed & pane.bit() == 0
    }

    /// Whether `pane` was made full size, covering the chat.
    pub(crate) fn is_full(&self, pane: SidePane) -> bool {
        self.full == Some(pane)
    }

    /// Full size and its way back, Show the chat.
    pub(crate) fn set_full(&mut self, pane: SidePane, full: bool) {
        if full {
            self.full = Some(pane);
        } else if self.full == Some(pane) {
            self.full = None;
        }
    }

    /// The next step is in the chat, so the chat has to be in view. Beside the
    /// chat the pane only gives up its full size. Where it covers the chat it has
    /// to go: `true` tells the pane to put itself away.
    pub(crate) fn uncover_chat(&mut self, pane: SidePane) -> bool {
        self.set_full(pane, false);
        !self.docked()
    }

    /// Whether `pane` sits beside the chat, and not over it.
    fn beside(&self, pane: SidePane) -> bool {
        self.docked() && !self.is_full(pane)
    }

    /// Whether the pane this frame draws covers the chat and the sidebar.
    pub(crate) fn covers_chat(&self) -> bool {
        self.showing.is_some_and(|(_, covers)| covers)
    }

    /// Whether this frame draws a pane at all.
    pub(crate) fn in_use(&self) -> bool {
        self.showing.is_some()
    }

    /// The pane this frame draws, for tests.
    #[cfg(test)]
    pub(crate) fn on_show(&self) -> Option<SidePane> {
        self.showing.map(|(pane, _)| pane)
    }
}

impl Shell {
    /// Opens `pane` beside the chat because the person pressed something for it.
    pub(crate) fn ask_side_pane(&mut self, pane: SidePane, cx: &mut Context<Self>) {
        self.side.ask(pane);
        cx.notify();
    }

    /// Close and Back to chat for any pane.
    pub(crate) fn close_side_pane(&mut self, pane: SidePane, cx: &mut Context<Self>) {
        self.side.close(pane);
        cx.notify();
    }

    /// Full size, and Show the chat when the pane already is.
    pub(crate) fn toggle_side_pane_full(&mut self, pane: SidePane, cx: &mut Context<Self>) {
        let full = !self.side.is_full(pane);
        self.side.set_full(pane, full);
        cx.notify();
    }

    /// The next step is in the message box, so no pane may cover it. One that would steps
    /// aside as after its own Close, and one beside the chat only gives up its full size.
    /// A workflow with something typed that cannot be saved asks about that first.
    pub(crate) fn show_message_box(&mut self, cx: &mut Context<Self>) {
        for pane in self.panes_with_something(cx) {
            if self.side.uncover_chat(pane) {
                self.leave_side_pane(pane, cx);
            }
        }
    }

    /// Gives the place beside the chat to something else: a project's tools. Every pane
    /// that has something to show here goes as after its own Close, so none comes up from
    /// under another.
    pub(crate) fn put_side_pane_away(&mut self, cx: &mut Context<Self>) {
        for pane in self.panes_with_something(cx) {
            self.leave_side_pane(pane, cx);
        }
    }

    /// The panes that are open and have something to show for the chat on screen.
    fn panes_with_something(&self, cx: &mut Context<Self>) -> Vec<SidePane> {
        SidePane::ALL
            .iter()
            .copied()
            .filter(|pane| self.side.is_open(*pane) && pane.view(self, cx).is_some())
            .collect()
    }

    /// Each pane's own Close. A workflow with something typed that cannot be saved asks
    /// about that first, and stays until that is answered.
    fn leave_side_pane(&mut self, pane: SidePane, cx: &mut Context<Self>) {
        match pane {
            SidePane::Screen => self.drop_screen(),
            SidePane::Workflow => self.leave_workflow(cx),
            SidePane::Code => self.close_side_pane(SidePane::Code, cx),
        }
    }

    /// Forgets which pane the last frame drew. The shell calls this before it
    /// builds the page, so a page with no slot leaves none on show.
    pub(crate) fn begin_side_pane(&mut self) {
        self.side.showing = None;
        self.side.chat_keeps_its_width = false;
    }

    /// The pane in the slot, placed: a column beside the chat, or a layer over
    /// it. The caller adds it to the row that holds the sidebar and the chat.
    pub(crate) fn side_pane(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        // The slot is beside the chat, so a page without one has none. A project's chat is
        // on the project's own page.
        if !self.chat_on_screen(cx) {
            return None;
        }
        let order = self.side.order.clone();
        let (pane, view) = order
            .into_iter()
            .filter(|pane| self.side.is_open(*pane))
            .find_map(|pane| pane.view(self, cx).map(|view| (pane, view)))?;
        let beside = self.side.beside(pane);
        self.side.showing = Some((pane, !beside));
        self.chat_comes_after_the_pane();
        let t = design::tokens(cx);
        let slot = div()
            .id("side-pane")
            .test_support()
            .track_focus(&self.side.focus)
            // Holds the keyboard for the pane without being a stop of its own.
            .tab_stop(false)
            .h_full();
        let roomy = self.side.window == InWindow::WholeChat;
        self.side.chat_keeps_its_width = beside && roomy && matches!(view.room, Room::Rest);
        let slot = match (beside, view.room) {
            // As wide as it is ever to be, and it alone gives way to the chat.
            (true, Room::Rest) if roomy => slot
                .flex_basis(t.workflow.pane_max_width)
                .flex_grow_0()
                .flex_shrink_1()
                .min_w_0()
                .border_l_1()
                .border_color(cx.theme().border),
            (true, Room::Half | Room::Rest) => slot
                .flex_1()
                .min_w_0()
                .border_l_1()
                .border_color(cx.theme().border),
            (true, Room::Inspector) => slot
                .w(t.layout.inspector_width)
                .max_w(t.layout.inspector_width)
                .flex_shrink_0(),
            (false, Room::Half | Room::Rest | Room::Inspector) => {
                slot.absolute().inset_0().occlude()
            }
        };
        Some(slot.child(view.body).into_any_element())
    }

    /// Moves the keyboard with the pane. The shell calls this once the page for
    /// this frame is built.
    ///
    /// A pane the person asked for, or one that covers the chat, takes the
    /// keyboard: what is on screen is what the keys reach. A pane that opens by
    /// itself beside the chat leaves the keyboard where it is, so a sentence
    /// being typed is not cut off. When a pane that held the keyboard goes, the
    /// message box gets it back, or the area around it while Enter would send what
    /// is in the box.
    pub(crate) fn follow_side_pane(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now = self.side.showing;
        let before = std::mem::replace(&mut self.side.shown, now);
        let asked = std::mem::take(&mut self.side.asked);
        if now == before && !asked {
            return;
        }
        // Read from the frame before: the pane and its buttons are still known.
        let held = self.side.focus.contains_focused(window, cx);
        match now {
            Some((pane, covers)) => {
                // Already inside the pane that stays: the control in use keeps it.
                let stays = before.is_some_and(|(was, _)| was == pane);
                if !(held && stays) && (asked || covers || held) {
                    self.side.focus.focus(window, cx);
                }
            }
            None if held => {
                if self.chat_on_screen(cx) {
                    self.return_to_message_box(window, cx);
                } else {
                    // Another page is in front: Tab starts from its first control.
                    self.focus_shell(window, cx);
                }
            }
            None => {}
        }
    }

    /// Whether the keyboard is in the pane beside the chat.
    #[cfg(test)]
    pub(crate) fn side_pane_focused(&self, window: &Window, cx: &App) -> bool {
        self.side.focus.contains_focused(window, cx)
    }
}

#[cfg(test)]
mod tests {
    use super::SidePane;
    use crate::Shell;
    use crate::design;
    use gpui_kit::component::{Root, Theme, ThemeMode};
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{
        AppContext as _, Entity, Focusable as _, TestAppContext, WindowHandle, px, size,
    };
    use sovra_core::artifacts::{
        Artifact, ArtifactDraft, ArtifactEvent, ArtifactKind, ArtifactSource,
    };
    use sovra_core::models::InterfaceScale;
    use sovra_core::screens::ScreenSpec;
    use sovra_core::{AgUiEvent, Event, LiveActivity, Timestamp, WorkspaceState};
    use sovra_runtime::Client;

    struct Bench {
        window: WindowHandle<Root>,
        shell: Entity<Shell>,
        events: async_channel::Sender<Event>,
        // Also kept so sending a command from the shell never fails for a closed channel.
        commands: async_channel::Receiver<sovra_core::Command>,
    }

    impl Bench {
        fn open(
            cx: &mut TestAppContext,
            (width, height, percent): (f32, f32, u16),
            mode: ThemeMode,
        ) -> Self {
            let (client, commands, events) = Client::loopback();
            cx.update(|cx| {
                crate::init(client, cx);
                Theme::change(mode, None, cx);
                design::set_interface_scale(InterfaceScale::from_percent(percent), cx);
            });
            let mut shell = None;
            let window = cx.open_window(size(px(width), px(height)), |window, cx| {
                let view = cx.new(|cx| Shell::new(0, window, cx));
                shell = Some(view.clone());
                Root::new(view, window, cx)
            });
            Self {
                window,
                shell: shell.unwrap(),
                events,
                commands,
            }
        }

        fn settle(cx: &mut TestAppContext) {
            cx.executor()
                .advance_clock(std::time::Duration::from_millis(16));
            cx.run_until_parked();
        }

        /// A reply in the open chat writes code, which is what fills the code panel.
        fn write_code(&self, cx: &mut TestAppContext) {
            self.write_code_in(WorkspaceState::new(0).session_id, cx);
        }

        /// The same in the chat called `session_id`.
        fn write_code_in(&self, session_id: String, cx: &mut TestAppContext) {
            self.events
                .send_blocking(Event::AgUi {
                    session_id,
                    event: AgUiEvent::ActivitySnapshot {
                        message_id: "source".into(),
                        activity: LiveActivity::CodeWriting {
                            artifact_id: None,
                            language: "html".into(),
                            content: "<h1>Garden club</h1>".into(),
                        },
                    },
                })
                .unwrap();
            Self::settle(cx);
        }

        /// A screen is in saved work, ready to be opened from its card.
        fn save_screen(&self, cx: &mut TestAppContext) {
            let spec = ScreenSpec::new(
                "Shows what is due this week.",
                "<h1>Due</h1>",
                "",
                "",
                Vec::new(),
            )
            .expect("a plain heading is a valid screen");
            let screen = Artifact::from_draft(
                "due".into(),
                ArtifactDraft {
                    title: "Due this week".into(),
                    kind: ArtifactKind::Screen,
                    language: String::new(),
                    content: spec.to_content(),
                    source: ArtifactSource::default(),
                },
                Timestamp(1),
            );
            self.events
                .send_blocking(Event::Artifacts(ArtifactEvent::Loaded(vec![screen])))
                .unwrap();
            Self::settle(cx);
        }

        fn on_show(&self, cx: &mut TestAppContext) -> Option<SidePane> {
            let shell = self.shell.clone();
            cx.update_window(self.window.into(), |_, window, cx| {
                window.render_frame(cx);
                shell.read(cx).side.on_show()
            })
            .unwrap()
        }
    }

    const SIZES: [(f32, f32, u16); 3] = [(640., 420., 100), (2560., 1440., 100), (640., 420., 200)];

    #[gpui_kit::test]
    fn opening_one_pane_takes_the_slot_from_another(cx: &mut TestAppContext) {
        for size in SIZES {
            let bench = Bench::open(cx, size, ThemeMode::Dark);
            assert_eq!(bench.on_show(cx), None, "{size:?}");
            bench.write_code(cx);
            assert_eq!(bench.on_show(cx), Some(SidePane::Code), "{size:?}");
            bench.save_screen(cx);
            let shell = bench.shell.clone();
            cx.update_window(bench.window.into(), |_, window, cx| {
                shell.update(cx, |shell, cx| shell.open_artifact("due", cx));
                window.render_frame(cx);
                assert!(window.find("screen-pane").visible(), "{size:?}");
                assert!(
                    window.try_find("code-writing-panel").is_none(),
                    "the code panel stayed beside the screen at {size:?}"
                );
                assert_eq!(window.find_all("side-pane").len(), 1, "{size:?}");
                assert_eq!(shell.read(cx).side.on_show(), Some(SidePane::Screen));

                // The code was never put away, so it has the slot back.
                window.click("screen-close", cx);
                window.render_frame(cx);
                assert!(window.try_find("screen-pane").is_none(), "{size:?}");
                assert!(window.find("code-writing-panel").visible(), "{size:?}");
                assert_eq!(window.find_all("side-pane").len(), 1, "{size:?}");

                window.click("code-panel-close", cx);
                window.render_frame(cx);
                assert!(window.try_find("side-pane").is_none(), "{size:?}");
                assert_eq!(shell.read(cx).side.on_show(), None);

                // Show code on the reply brings it back.
                shell.update(cx, |shell, cx| shell.show_code_panel(true, cx));
                window.render_frame(cx);
                assert!(window.find("code-writing-panel").visible(), "{size:?}");

                // Put away while the screen has the slot, it stays away after it.
                shell.update(cx, |shell, cx| {
                    shell.open_artifact("due", cx);
                    shell.show_code_panel(false, cx);
                });
                window.render_frame(cx);
                assert_eq!(shell.read(cx).side.on_show(), Some(SidePane::Screen));
                window.click("screen-close", cx);
                window.render_frame(cx);
                assert!(window.try_find("side-pane").is_none(), "{size:?}");
                window.remove_window();
            })
            .unwrap();
        }
    }

    /// Opens a workflow beside the chat, as pressing its row does, and has the
    /// desk answer with it.
    fn open_workflow(bench: &Bench, cx: &mut TestAppContext) {
        use sovra_core::workflow_desk::{DeskEvent, DeskRecord, ViewParts, view};
        use sovra_core::workflows::{Definition, WorkflowId, builtin_actions};
        let id = WorkflowId::from("morning");
        let shell = bench.shell.clone();
        cx.update(|cx| shell.update(cx, |shell, cx| shell.open_workflow(id.clone(), cx)));
        let opened = view(
            &ViewParts {
                definition: &Definition::draft(id, "Morning summary"),
                record: &DeskRecord::default(),
                versions: &[],
                proposals: &[],
                can_undo: false,
                can_redo: false,
                created_at: Timestamp(1),
                updated_at: Timestamp(1),
                now: Timestamp(1),
            },
            &builtin_actions(),
            &sovra_core::LocalZone::utc(),
        );
        bench
            .events
            .send_blocking(Event::WorkflowDesk(DeskEvent::Opened {
                view: Box::new(opened),
            }))
            .unwrap();
        Bench::settle(cx);
    }

    #[gpui_kit::test]
    fn the_pane_the_person_opened_last_is_the_one_they_see(cx: &mut TestAppContext) {
        for size in SIZES {
            let bench = Bench::open(cx, size, ThemeMode::Dark);
            bench.save_screen(cx);
            open_workflow(&bench, cx);
            assert_eq!(bench.on_show(cx), Some(SidePane::Workflow), "{size:?}");
            // Code that a reply in the workflow's chat writes opens its panel
            // by itself. That never takes the slot from a pane the person opened.
            let shell = bench.shell.clone();
            let chat = cx.update(|cx| shell.read(cx).state.session_id.clone());
            assert!(
                sovra_core::workflow_chat::is_workflow_chat(&chat),
                "{size:?}"
            );
            bench.write_code_in(chat, cx);
            assert_eq!(bench.on_show(cx), Some(SidePane::Workflow), "{size:?}");
            cx.update_window(bench.window.into(), |_, window, cx| {
                assert!(window.find("workflow-pane").visible(), "{size:?}");
                assert_eq!(window.find_all("side-pane").len(), 1, "{size:?}");
                assert!(shell.read(cx).side_pane_focused(window, cx), "{size:?}");

                // A screen opened after the workflow comes in front of it, and
                // the workflow has the slot back when the screen is closed.
                shell.update(cx, |shell, cx| shell.open_artifact("due", cx));
                window.render_frame(cx);
                assert_eq!(shell.read(cx).side.on_show(), Some(SidePane::Screen));
                assert!(window.try_find("workflow-pane").is_none(), "{size:?}");
                window.click("screen-close", cx);
                window.render_frame(cx);
                assert_eq!(shell.read(cx).side.on_show(), Some(SidePane::Workflow));

                // The other way round: the workflow opened after a screen.
                shell.update(cx, |shell, cx| {
                    shell.open_artifact("due", cx);
                    shell.open_workflow(sovra_core::workflows::WorkflowId::from("morning"), cx);
                });
                window.render_frame(cx);
                assert_eq!(shell.read(cx).side.on_show(), Some(SidePane::Workflow));
                assert!(window.try_find("screen-pane").is_none(), "{size:?}");

                // Show code is asked for too, so it comes in front in its turn.
                shell.update(cx, |shell, cx| shell.show_code_panel(true, cx));
                window.render_frame(cx);
                assert_eq!(shell.read(cx).side.on_show(), Some(SidePane::Code));
                window.click("code-panel-close", cx);
                window.render_frame(cx);
                assert_eq!(shell.read(cx).side.on_show(), Some(SidePane::Workflow));

                // Closing the workflow leaves the screen, which was never closed.
                window.click("workflow-close", cx);
                window.render_frame(cx);
                assert_eq!(shell.read(cx).side.on_show(), Some(SidePane::Screen));
                assert!(window.try_find("workflow-pane").is_none(), "{size:?}");
                window.remove_window();
            })
            .unwrap();
        }
    }

    #[gpui_kit::test]
    fn a_pane_sits_beside_the_chat_from_large_and_covers_it_below(cx: &mut TestAppContext) {
        // 75rem is where Large starts: 1200px at 100% text, 2400px at 200%.
        for (width, height, percent, beside) in [
            (640., 420., 100, false),
            (1199., 900., 100, false),
            (1200., 900., 100, true),
            (2560., 1440., 100, true),
            (640., 420., 200, false),
            (2399., 1440., 200, false),
            (2560., 1440., 200, true),
        ] {
            for mode in [ThemeMode::Dark, ThemeMode::Light] {
                let where_ = format!("{width}×{height} at {percent}% {mode:?}");
                let bench = Bench::open(cx, (width, height, percent), mode);
                bench.write_code(cx);
                bench.save_screen(cx);
                let shell = bench.shell.clone();
                cx.update_window(bench.window.into(), |_, window, cx| {
                    window.render_frame(cx);
                    let tokens = design::tokens(cx);
                    let rem = window.rem_size();
                    let near = |a: gpui_kit::Pixels, b: gpui_kit::Pixels| (a - b).abs() <= px(1.);
                    let body = window.find("sovra-main-workspace").bounds();

                    // The code panel: a narrow column beside the chat, or over it.
                    let slot = window.find("side-pane").bounds();
                    assert!(window.find("code-writing-panel").visible(), "{where_}");
                    if beside {
                        let chat = window.find("sovra-chat-main").bounds();
                        assert!(
                            near(slot.size.width, tokens.layout.inspector_width.to_pixels(rem)),
                            "the code panel is not its own width at {where_}: {slot:?}"
                        );
                        assert!(near(slot.right(), body.right()), "{where_}: {slot:?}");
                        assert!(chat.right() <= slot.left() + px(1.), "{where_}: {chat:?}");
                        assert!(
                            chat.size.width >= tokens.layout.content_min_width.to_pixels(rem),
                            "the chat is squeezed at {where_}: {chat:?}"
                        );
                    } else {
                        assert_eq!(slot, body, "the code panel leaves chat showing at {where_}");
                    }

                    // A screen: half the room beside the chat, or over it.
                    shell.update(cx, |shell, cx| shell.open_artifact("due", cx));
                    window.render_frame(cx);
                    let slot = window.find("side-pane").bounds();
                    assert!(window.find("screen-pane").visible(), "{where_}");
                    if beside {
                        let chat = window.find("sovra-chat-main").bounds();
                        let sidebar = window.find("sovra-sidebar").bounds();
                        let half = (body.size.width - sidebar.size.width) / 2.;
                        assert!(
                            near(slot.size.width, half) && near(chat.size.width, half),
                            "the screen and the chat do not share the room at {where_}: {slot:?} {chat:?}"
                        );
                        assert!(near(slot.right(), body.right()), "{where_}: {slot:?}");
                        assert!(
                            chat.size.width >= tokens.layout.content_min_width.to_pixels(rem),
                            "the chat is squeezed at {where_}: {chat:?}"
                        );
                        // Full size covers the chat; Show the chat puts it back beside.
                        window.click("screen-full", cx);
                        window.render_frame(cx);
                        assert_eq!(window.find("side-pane").bounds(), body, "{where_}");
                        window.click("screen-full", cx);
                        window.render_frame(cx);
                        assert_eq!(window.find("side-pane").bounds(), slot, "{where_}");
                    } else {
                        assert_eq!(slot, body, "the screen leaves chat showing at {where_}");
                        assert!(
                            window.try_find("screen-full").is_none(),
                            "Full size is offered where the screen already covers the chat at {where_}"
                        );
                    }
                    for edge in [slot, window.find("screen-close").bounds()] {
                        assert!(
                            edge.left() >= px(0.)
                                && edge.right() <= px(width) + px(1.)
                                && edge.top() >= px(0.)
                                && edge.bottom() <= px(height) + px(1.),
                            "{where_}: {edge:?}"
                        );
                    }
                    window.remove_window();
                })
                .unwrap();
                cx.update(|cx| design::set_interface_scale(InterfaceScale::default(), cx));
            }
        }
    }

    #[gpui_kit::test]
    fn resizing_the_window_moves_an_open_pane_between_beside_and_over(cx: &mut TestAppContext) {
        let bench = Bench::open(cx, (2560., 1440., 100), ThemeMode::Dark);
        bench.save_screen(cx);
        let shell = bench.shell.clone();
        let window = bench.window;
        cx.update_window(window.into(), |_, window, cx| {
            shell.update(cx, |shell, cx| shell.open_artifact("due", cx));
            window.render_frame(cx);
            assert!(window.find("screen-full").visible());
        })
        .unwrap();
        cx.simulate_window_resize(window.into(), size(px(640.), px(420.)));
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            let body = window.find("sovra-main-workspace").bounds();
            assert_eq!(window.find("side-pane").bounds(), body);
            assert!(window.try_find("screen-full").is_none());
            // It now hides the message box, so the keyboard is with it.
            assert!(shell.read(cx).side_pane_focused(window, cx));
        })
        .unwrap();
    }

    fn message_box_focused(
        shell: &Entity<Shell>,
        window: &gpui_kit::Window,
        cx: &gpui_kit::App,
    ) -> bool {
        shell
            .read(cx)
            .composer_input
            .read(cx)
            .focus_handle(cx)
            .is_focused(window)
    }

    #[gpui_kit::test]
    fn the_keyboard_goes_into_an_opened_pane_and_back_to_the_message_box(cx: &mut TestAppContext) {
        for size in SIZES {
            for mode in [ThemeMode::Dark, ThemeMode::Light] {
                let where_ = format!("{size:?} {mode:?}");
                let bench = Bench::open(cx, size, mode);
                bench.save_screen(cx);
                bench.write_code(cx);
                let shell = bench.shell.clone();
                cx.update_window(bench.window.into(), |_, window, cx| {
                    // Put the code panel away first: this part is about one pane.
                    shell.update(cx, |shell, cx| shell.show_code_panel(false, cx));
                    window.render_frame(cx);
                    window.click("chat-composer-input", cx);
                    window.render_frame(cx);
                    assert!(message_box_focused(&shell, window, cx), "{where_}");

                    // A screen opened from its card takes the keyboard.
                    shell.update(cx, |shell, cx| shell.open_artifact("due", cx));
                    window.render_frame(cx);
                    assert!(shell.read(cx).side_pane_focused(window, cx), "{where_}");
                    assert!(!message_box_focused(&shell, window, cx), "{where_}");

                    // Tab reaches the pane's own controls, and Close gives the
                    // keyboard back to the message box.
                    let mut reached = false;
                    for _ in 0..20 {
                        window.press("tab", cx);
                        window.render_frame(cx);
                        if window.find("screen-close").focused() == Some(true) {
                            reached = true;
                            break;
                        }
                    }
                    assert!(reached, "Tab never reaches Close at {where_}");
                    assert!(shell.read(cx).side_pane_focused(window, cx), "{where_}");
                    window.press("enter", cx);
                    window.render_frame(cx);
                    assert!(window.try_find("side-pane").is_none(), "{where_}");
                    assert!(message_box_focused(&shell, window, cx), "{where_}");

                    // Show code is asked for too, and Back to chat returns the same way.
                    shell.update(cx, |shell, cx| shell.show_code_panel(true, cx));
                    window.render_frame(cx);
                    assert!(shell.read(cx).side_pane_focused(window, cx), "{where_}");
                    window.click("code-panel-close", cx);
                    window.render_frame(cx);
                    assert!(message_box_focused(&shell, window, cx), "{where_}");
                    window.remove_window();
                })
                .unwrap();
                cx.update(|cx| design::set_interface_scale(InterfaceScale::default(), cx));
            }
        }
    }

    /// How a pane is put away.
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum ClosedBy {
        Key,
        /// With a hand on the mouse, which moves a little while the key is down.
        KeyAndMovingMouse,
        Mouse,
    }

    /// Opens `pane` for a chat whose message box holds `words`. Also says the name of
    /// the button that puts it away.
    fn open_over_words(
        cx: &mut TestAppContext,
        size: (f32, f32, u16),
        pane: SidePane,
        words: &str,
    ) -> (Bench, &'static str) {
        let bench = Bench::open(cx, size, ThemeMode::Light);
        let shell = bench.shell.clone();
        let close = match pane {
            SidePane::Screen => {
                bench.save_screen(cx);
                cx.update(|cx| shell.update(cx, |shell, cx| shell.open_artifact("due", cx)));
                "screen-close"
            }
            SidePane::Workflow => {
                open_workflow(&bench, cx);
                "workflow-close"
            }
            SidePane::Code => {
                bench.write_code(cx);
                cx.update(|cx| shell.update(cx, |shell, cx| shell.show_code_panel(true, cx)));
                "code-panel-close"
            }
        };
        cx.update_window(bench.window.into(), |_, window, cx| {
            window.render_frame(cx);
            let words = words.to_owned();
            shell.update(cx, |shell, cx| {
                shell
                    .composer_input
                    .update(cx, |input, cx| input.set_value(words, window, cx));
            });
            window.render_frame(cx);
            assert_eq!(shell.read(cx).side.on_show(), Some(pane), "{size:?}");
        })
        .unwrap();
        (bench, close)
    }

    /// Opens `pane` for a chat whose message box holds `words`, and puts it away.
    fn close_over_words(
        cx: &mut TestAppContext,
        size: (f32, f32, u16),
        pane: SidePane,
        words: &str,
        closed: ClosedBy,
    ) -> Bench {
        let (bench, close) = open_over_words(cx, size, pane, words);
        let shell = bench.shell.clone();
        cx.update_window(bench.window.into(), |_, window, cx| {
            let where_ = format!("{pane:?} {closed:?} {size:?}");
            assert!(shell.read(cx).side_pane_focused(window, cx), "{where_}");
            if closed == ClosedBy::Mouse {
                window.click(close, cx);
            } else {
                for _ in 0..40 {
                    if window.find(close).focused() == Some(true) {
                        break;
                    }
                    window.press("tab", cx);
                    window.render_frame(cx);
                }
                assert_eq!(window.find(close).focused(), Some(true), "{where_}");
                let keystroke = gpui_kit::Keystroke::parse("enter").unwrap();
                window.dispatch_event(
                    gpui_kit::PlatformInput::KeyDown(gpui_kit::KeyDownEvent {
                        keystroke: keystroke.clone(),
                        is_held: false,
                        prefer_character_input: false,
                    }),
                    cx,
                );
                if closed == ClosedBy::KeyAndMovingMouse {
                    window.dispatch_event(
                        gpui_kit::PlatformInput::MouseMove(gpui_kit::MouseMoveEvent {
                            position: gpui_kit::point(px(3.), px(3.)),
                            ..Default::default()
                        }),
                        cx,
                    );
                }
                window.dispatch_event(
                    gpui_kit::PlatformInput::KeyUp(gpui_kit::KeyUpEvent { keystroke }),
                    cx,
                );
            }
            window.render_frame(cx);
            assert!(window.try_find("side-pane").is_none(), "{where_}");
        })
        .unwrap();
        cx.update(|cx| design::set_interface_scale(InterfaceScale::default(), cx));
        bench
    }

    const WORDS: &str = "Please tell Sam that";

    #[gpui_kit::test]
    fn a_second_enter_after_closing_a_pane_sends_no_half_written_message(cx: &mut TestAppContext) {
        for size in SIZES {
            for pane in [SidePane::Screen, SidePane::Workflow, SidePane::Code] {
                for closed in [ClosedBy::Key, ClosedBy::KeyAndMovingMouse] {
                    let where_ = format!("{pane:?} {closed:?} {size:?}");
                    let bench = close_over_words(cx, size, pane, WORDS, closed);
                    let shell = bench.shell.clone();
                    while bench.commands.try_recv().is_ok() {}
                    let said = cx.update(|cx| shell.read(cx).state.messages.len());
                    // What a key sets off comes when the window is done with it, so each
                    // press is an update of its own.
                    for _ in 0..2 {
                        cx.update_window(bench.window.into(), |_, window, cx| {
                            window.press("enter", cx);
                            window.render_frame(cx);
                        })
                        .unwrap();
                    }
                    Bench::settle(cx);
                    let sent: Vec<_> =
                        std::iter::from_fn(|| bench.commands.try_recv().ok()).collect();
                    assert!(sent.is_empty(), "{where_}: {sent:?}");
                    cx.update_window(bench.window.into(), |_, window, cx| {
                        let after = shell.read(cx);
                        assert_eq!(after.state.messages.len(), said, "{where_}");
                        assert_eq!(after.composer_input.read(cx).value(), WORDS, "{where_}");
                        // The area around the box has the keyboard, and Tab goes on
                        // to the box itself.
                        assert!(!message_box_focused(&shell, window, cx), "{where_}");
                        let area = window.find("chat-composer-input");
                        assert_eq!(area.focused(), Some(true), "{where_}");
                        assert_eq!(area.label(), Some("Your message"), "{where_}");
                        window.press("tab", cx);
                        window.render_frame(cx);
                        assert!(message_box_focused(&shell, window, cx), "{where_}");
                        // Then the box has the only name.
                        assert_eq!(window.find("chat-composer-input").label(), None, "{where_}");
                        window.remove_window();
                    })
                    .unwrap();
                }
            }
        }
    }

    #[gpui_kit::test]
    fn an_empty_message_box_or_a_click_gets_the_keyboard_at_once(cx: &mut TestAppContext) {
        for size in SIZES {
            for pane in [SidePane::Screen, SidePane::Workflow, SidePane::Code] {
                for (words, closed) in [
                    ("", ClosedBy::Key),
                    // Spaces and empty lines are no message: Enter sends nothing.
                    (" \n ", ClosedBy::Key),
                    ("", ClosedBy::Mouse),
                    (WORDS, ClosedBy::Mouse),
                ] {
                    let bench = close_over_words(cx, size, pane, words, closed);
                    let shell = bench.shell.clone();
                    cx.update_window(bench.window.into(), |_, window, cx| {
                        assert!(
                            message_box_focused(&shell, window, cx),
                            "{words:?} {pane:?} {closed:?} {size:?}"
                        );
                        window.remove_window();
                    })
                    .unwrap();
                }
            }
        }
    }

    /// **Try the example** on Skills, pressed while a pane is open for the chat. The
    /// words, or the question about the message that is there, are what the person comes
    /// to see.
    #[gpui_kit::test]
    fn a_pane_steps_aside_for_words_a_button_puts_into_the_box(cx: &mut TestAppContext) {
        const EXAMPLE: &str = "/table Compare three phones by price";
        for size in SIZES {
            for pane in [SidePane::Screen, SidePane::Workflow, SidePane::Code] {
                for words in ["", WORDS] {
                    let where_ = format!("{pane:?} {words:?} {size:?}");
                    let (bench, _) = open_over_words(cx, size, pane, words);
                    let shell = bench.shell.clone();
                    cx.update_window(bench.window.into(), |_, window, cx| {
                        shell.update(cx, |shell, cx| {
                            shell.select_tab(sovra_core::NavTab::Skills, cx);
                        });
                        window.render_frame(cx);
                        // As the buttons do: the chat first, then the words.
                        shell.update(cx, |shell, cx| {
                            shell.select_tab(sovra_core::NavTab::Chat, cx);
                            shell.offer_words(EXAMPLE, window, cx);
                        });
                    })
                    .unwrap();
                    Bench::settle(cx);
                    cx.update_window(bench.window.into(), |_, window, cx| {
                        window.render_frame(cx);
                        // Where there is room for both, the pane stays beside the chat.
                        let beside = size.0 > 2000.;
                        assert_eq!(window.try_find("side-pane").is_some(), beside, "{where_}");
                        assert!(window.find("chat-composer-input").visible(), "{where_}");
                        let held = shell.read(cx).composer_input.read(cx).value();
                        assert_eq!(held, if words.is_empty() { EXAMPLE } else { words });
                        assert_eq!(
                            window.try_find("composer-unsent").is_some(),
                            !words.is_empty(),
                            "{where_}"
                        );
                        window.remove_window();
                    })
                    .unwrap();
                    cx.update(|cx| design::set_interface_scale(InterfaceScale::default(), cx));
                }
            }
        }
    }

    #[gpui_kit::test]
    fn escape_closes_no_pane_and_so_moves_no_keyboard_to_the_message_box(cx: &mut TestAppContext) {
        for size in SIZES {
            let bench = Bench::open(cx, size, ThemeMode::Light);
            open_workflow(&bench, cx);
            let shell = bench.shell.clone();
            cx.update_window(bench.window.into(), |_, window, cx| {
                window.render_frame(cx);
                for _ in 0..3 {
                    window.press("escape", cx);
                    window.render_frame(cx);
                }
                assert!(window.find("workflow-pane").visible(), "{size:?}");
                assert!(shell.read(cx).side_pane_focused(window, cx), "{size:?}");
                window.remove_window();
            })
            .unwrap();
            cx.update(|cx| design::set_interface_scale(InterfaceScale::default(), cx));
        }
    }

    #[gpui_kit::test]
    fn the_keyboard_never_goes_under_a_pane_that_covers_the_chat(cx: &mut TestAppContext) {
        for (size, full) in [
            ((640., 420., 100), false),
            ((640., 420., 200), false),
            ((2560., 1440., 100), true),
        ] {
            let bench = Bench::open(cx, size, ThemeMode::Light);
            bench.save_screen(cx);
            let shell = bench.shell.clone();
            cx.update_window(bench.window.into(), |_, window, cx| {
                shell.update(cx, |shell, cx| shell.open_artifact("due", cx));
                window.render_frame(cx);
                if full {
                    window.click("screen-full", cx);
                    window.render_frame(cx);
                }
                // What is under the pane is not there: not for the Tab key, and
                // not for a screen reader, which reads what is drawn.
                for under in ["sovra-sidebar", "sovra-chat-main", "chat-composer-input"] {
                    assert!(window.try_find(under).is_none(), "{under} at {size:?}");
                }
                // Twice round, both ways, and the message box never has it.
                for key in ["tab", "shift-tab"] {
                    let mut rounds = 0;
                    for _ in 0..30 {
                        window.press(key, cx);
                        window.render_frame(cx);
                        assert!(
                            !message_box_focused(&shell, window, cx),
                            "{key} at {size:?}"
                        );
                        rounds += usize::from(window.find("screen-close").focused() == Some(true));
                    }
                    assert!(rounds >= 2, "{key} went {rounds} times round at {size:?}");
                }
                // Closed, the chat is there again and has the keyboard.
                for _ in 0..30 {
                    if window.find("screen-close").focused() == Some(true) {
                        break;
                    }
                    window.press("tab", cx);
                    window.render_frame(cx);
                }
                window.press("enter", cx);
                window.render_frame(cx);
                assert!(window.find("sovra-chat-main").visible(), "{size:?}");
                assert!(window.find("sovra-sidebar").visible(), "{size:?}");
                assert!(message_box_focused(&shell, window, cx), "{size:?}");
                window.remove_window();
            })
            .unwrap();
            cx.update(|cx| design::set_interface_scale(InterfaceScale::default(), cx));
        }
    }

    #[gpui_kit::test]
    fn the_keyboard_reaches_a_pane_and_the_chat_that_stands_beside_it(cx: &mut TestAppContext) {
        let bench = Bench::open(cx, (2560., 1440., 100), ThemeMode::Light);
        bench.save_screen(cx);
        let shell = bench.shell.clone();
        cx.update_window(bench.window.into(), |_, window, cx| {
            shell.update(cx, |shell, cx| shell.open_artifact("due", cx));
            window.render_frame(cx);
            for key in ["tab", "shift-tab"] {
                let (mut sidebar, mut chat, mut pane) = (false, false, false);
                for _ in 0..80 {
                    window.press(key, cx);
                    window.render_frame(cx);
                    sidebar |= window.find("nav-projects").focused() == Some(true);
                    chat |= message_box_focused(&shell, window, cx);
                    pane |= window.find("screen-close").focused() == Some(true);
                }
                assert!(
                    sidebar && chat && pane,
                    "{key}: sidebar {sidebar}, chat {chat}, pane {pane}"
                );
            }
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn a_pane_that_opens_by_itself_beside_the_chat_leaves_typing_alone(cx: &mut TestAppContext) {
        // Beside the chat the message box stays in view, so a sentence being typed
        // goes on. Over the chat the box is hidden, so the keyboard goes with the pane.
        for (size, takes_keyboard) in [((2560., 1440., 100), false), ((640., 420., 100), true)] {
            let bench = Bench::open(cx, size, ThemeMode::Dark);
            let shell = bench.shell.clone();
            cx.update_window(bench.window.into(), |_, window, cx| {
                window.render_frame(cx);
                window.click("chat-composer-input", cx);
                window.render_frame(cx);
                assert!(message_box_focused(&shell, window, cx), "{size:?}");
            })
            .unwrap();
            bench.write_code(cx);
            cx.update_window(bench.window.into(), |_, window, cx| {
                window.render_frame(cx);
                assert!(window.find("code-writing-panel").visible(), "{size:?}");
                assert_eq!(
                    shell.read(cx).side_pane_focused(window, cx),
                    takes_keyboard,
                    "{size:?}"
                );
                assert_eq!(
                    message_box_focused(&shell, window, cx),
                    !takes_keyboard,
                    "{size:?}"
                );
                window.remove_window();
            })
            .unwrap();
        }
    }

    #[gpui_kit::test]
    fn another_page_has_no_pane_and_gets_the_keyboard_when_a_pane_sends_it_there(
        cx: &mut TestAppContext,
    ) {
        let bench = Bench::open(cx, (1600., 900., 100), ThemeMode::Dark);
        bench.save_screen(cx);
        let shell = bench.shell.clone();
        cx.update_window(bench.window.into(), |_, window, cx| {
            shell.update(cx, |shell, cx| shell.open_artifact("due", cx));
            window.render_frame(cx);
            assert!(shell.read(cx).side_pane_focused(window, cx));
            shell.update(cx, |shell, cx| {
                shell.select_tab(sovra_core::NavTab::Schedules, cx);
            });
            window.render_frame(cx);
            assert!(window.try_find("side-pane").is_none());
            assert!(!shell.read(cx).side_pane_focused(window, cx));
            assert!(!message_box_focused(&shell, window, cx));
            // The screen is still open for its chat.
            shell.update(cx, |shell, cx| {
                shell.select_tab(sovra_core::NavTab::Chat, cx);
            });
            window.render_frame(cx);
            assert!(window.find("screen-pane").visible());
        })
        .unwrap();
    }
}

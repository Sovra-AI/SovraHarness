//! The web view a running project's page is shown in.
//!
//! The page is the project's own code, so it is treated as any website: it gets no way
//! to talk to Sovra (no message channel, no script of Sovra's, no address of
//! Sovra's), keeps nothing after it closes, may use no camera, microphone or
//! clipboard, and downloads nothing. It stays on this computer
//! (`sovra_core::code::live_output::visit`). A link elsewhere is offered in Sovra's own
//! controls, because a page can press its own links but not Sovra's buttons.
//!
//! This is not the plugins' sealed browser: that one has a bridge and a stricter
//! policy, and neither is used here.

use std::time::Duration;

use gpui_kit::{
    Bounds, Context, InteractiveElement as _, IntoElement, ParentElement as _, Pixels, Render,
    Styled as _, Task, TestSupportExt as _, Window, canvas, div,
};
use sovra_core::code::live_output::{OutsideLink, PageAddress, Visit, visit};

use crate::design::{self, PageWidth, SovraStyled as _, TextRole};
#[cfg(target_os = "linux")]
use crate::plugin_workspace::embed;
use crate::plugin_workspace::{Placement, embed::Page};

/// How long "Reloaded" stays.
const SAID: Duration = Duration::from_secs(4);

/// What the browser says. The page can cause any of these, any number of times.
enum News {
    Loading,
    Loaded(String),
    /// A link that asks for a window of its own, to a page on this computer.
    Here(String),
    Outside(OutsideLink),
    #[cfg(target_os = "macos")]
    Crashed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Loading {
    Opening,
    Open,
    /// The person pressed Reload.
    Reloading,
    /// It has just come back.
    Reloaded,
}

pub(super) struct LivePage {
    /// Where the project's page is; Reload and a new start go here.
    address: PageAddress,
    /// Where the page is now: a link may have led to another page of the project.
    at: Option<String>,
    browser: Option<Page>,
    /// The browser is closed for good.
    closed: bool,
    /// The project's server stopped answering and has not come back yet.
    away: bool,
    signal: async_channel::Sender<News>,
    loading: Loading,
    said: Task<()>,
    /// A link elsewhere the person has not answered yet. A newer one waits its turn:
    /// the question never changes under the pointer.
    outside: Option<OutsideLink>,
    width: PageWidth,
    problem: Option<&'static str>,
    visible: bool,
    /// What the browser was last told, so an unchanged frame costs nothing.
    shown: Option<bool>,
    placed: Option<(Placement, f32)>,
    _news: Task<()>,
    #[cfg(target_os = "linux")]
    _gtk: Task<()>,
}

impl LivePage {
    pub(super) fn new(address: PageAddress, width: PageWidth, cx: &mut Context<Self>) -> Self {
        // Bounded: a page that floods it only loses its own news.
        let (signal, receiver) = async_channel::bounded(16);
        let news = cx.spawn(async move |page, cx| {
            while let Ok(news) = receiver.recv().await {
                if page
                    .update(cx, |page: &mut Self, cx| page.hear(news, cx))
                    .is_err()
                {
                    break;
                }
            }
        });
        #[cfg(target_os = "linux")]
        let gtk = cx.spawn(async move |page, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(16))
                    .await;
                if page
                    .update(cx, |page: &mut Self, _| {
                        if page.browser.is_some() {
                            embed::pump();
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        });
        Self {
            address,
            at: None,
            browser: None,
            closed: false,
            away: false,
            signal,
            loading: Loading::Opening,
            said: Task::ready(()),
            outside: None,
            width,
            problem: None,
            visible: false,
            shown: None,
            placed: None,
            _news: news,
            #[cfg(target_os = "linux")]
            _gtk: gtk,
        }
    }

    /// Ends the page now. Letting go of this view is not enough when its window is
    /// about to close: GPUI drops a view later than it destroys the window.
    pub(super) fn close(&mut self) {
        self.closed = true;
        self.browser = None;
    }

    /// A native page covers anything drawn over it, so it steps aside when asked to.
    pub(super) fn set_visible(&mut self, visible: bool) {
        self.visible = visible;
        self.sync_visibility();
    }

    pub(super) fn set_width(&mut self, width: PageWidth, cx: &mut Context<Self>) {
        self.width = width;
        cx.notify();
    }

    /// Its server is starting again: what the page shows is out of date.
    pub(super) fn went_away(&mut self) {
        self.away = true;
    }

    /// The project runs at `address`; news only when it was away or its server is
    /// another one now. The person stays on the page of it they are on.
    pub(super) fn runs_at(&mut self, address: &PageAddress, cx: &mut Context<Self>) {
        if !self.away && self.address.same_server(address) {
            return;
        }
        self.away = false;
        self.address = address.clone();
        self.at = None;
        self.outside = None;
        self.loading = Loading::Opening;
        self.go(address.url());
        cx.notify();
    }

    /// Loads the page again from its server, and says so.
    pub(super) fn reload(&mut self, cx: &mut Context<Self>) {
        self.outside = None;
        self.loading = Loading::Reloading;
        // Placing it tries to open the browser once more.
        self.problem = None;
        self.placed = None;
        if let Some(browser) = &self.browser {
            // A page that never came has nothing to load again.
            let done = if self.at.is_some() {
                browser.reload()
            } else {
                browser.load_url(self.address.url())
            };
            if let Err(error) = done {
                tracing::warn!(%error, "a project's page could not load again");
            }
        }
        cx.notify();
    }

    fn go(&self, url: &str) {
        if let Some(browser) = &self.browser
            && let Err(error) = browser.load_url(url)
        {
            tracing::warn!(%error, "a project's page could not open");
        }
    }

    /// `localhost:5173`, for the page that is in front now.
    pub(super) fn heading(&self) -> String {
        self.at
            .as_deref()
            .and_then(PageAddress::parse)
            .map_or_else(|| self.address.shown(), |at| at.shown())
    }

    /// What the person's own browser is given: the page they are looking at.
    pub(super) fn url(&self) -> String {
        self.at
            .as_deref()
            .and_then(PageAddress::parse)
            .map_or_else(|| self.address.url().to_owned(), |at| at.url().to_owned())
    }

    /// How loading goes, in a word; empty when there is nothing to say.
    pub(super) fn status(&self) -> &'static str {
        match self.loading {
            _ if self.problem.is_some() => "",
            Loading::Opening => "Opening…",
            Loading::Open => "",
            Loading::Reloading => "Reloading…",
            Loading::Reloaded => "Reloaded",
        }
    }

    pub(super) fn outside(&self) -> Option<&OutsideLink> {
        self.outside.as_ref()
    }

    /// The person answered the question about a link elsewhere.
    pub(super) fn take_outside(&mut self, cx: &mut Context<Self>) -> Option<OutsideLink> {
        cx.notify();
        self.outside.take()
    }

    fn hear(&mut self, news: News, cx: &mut Context<Self>) {
        match news {
            News::Loading => {
                if matches!(self.loading, Loading::Open | Loading::Reloaded) {
                    self.loading = Loading::Opening;
                }
            }
            News::Loaded(url) => {
                self.at = Some(url);
                // GTK settles its own layout while the page loads.
                self.placed = None;
                if self.loading == Loading::Reloading {
                    self.loading = Loading::Reloaded;
                    self.said = cx.spawn(async move |page, cx| {
                        cx.background_executor().timer(SAID).await;
                        let _ = page.update(cx, |page: &mut Self, cx| {
                            if page.loading == Loading::Reloaded {
                                page.loading = Loading::Open;
                                cx.notify();
                            }
                        });
                    });
                } else {
                    self.loading = Loading::Open;
                }
            }
            News::Here(url) => self.go(&url),
            News::Outside(link) => {
                self.outside.get_or_insert(link);
            }
            #[cfg(target_os = "macos")]
            News::Crashed => {
                self.browser = None;
                self.problem = Some("The page stopped working. Press Reload to open it again.");
            }
        }
        cx.notify();
    }

    /// A pane with no room for the page hides it rather than letting it spill out.
    fn sync_visibility(&mut self) {
        let show = self.visible && self.placed.is_some();
        if let Some(browser) = &self.browser
            && self.shown != Some(show)
        {
            self.shown = Some(show);
            if let Err(error) = browser.show(show) {
                tracing::warn!(%error, "a project's page could not be shown or hidden");
            }
        }
    }

    fn place(&mut self, pane: Bounds<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        // Native child windows ignore GPUI's clipping, so clip to the pane here.
        let pane = pane.intersect(&window.content_mask().bounds);
        let scale = window.scale_factor();
        let Some(placement) = Placement::new(pane, scale) else {
            self.placed = None;
            self.sync_visibility();
            return;
        };
        if self.browser.is_none() && self.problem.is_none() && !self.closed {
            match self.build(placement, window) {
                Ok(browser) => {
                    self.browser = Some(browser);
                    self.shown = None;
                    self.placed = None;
                }
                Err(error) => {
                    tracing::warn!(%error, "a project's page could not be shown in Sovra");
                    self.problem = Some(
                        "Sovra can't show web pages on this computer. Press Open in browser to see your project there.",
                    );
                    cx.notify();
                }
            }
        }
        if self.placed == Some((placement, scale)) {
            return;
        }
        self.placed = Some((placement, scale));
        // Showing first matters: GTK drops a size given to a hidden widget.
        self.sync_visibility();
        if let Some(browser) = &self.browser
            && let Err(error) = browser.place(placement, scale)
        {
            tracing::warn!(%error, "a project's page could not be moved");
        }
    }

    fn build(&self, placement: Placement, window: &Window) -> Result<Page, String> {
        // Asked before anything native starts: a window that can hold no page (a test's)
        // must not start GTK either.
        wry::raw_window_handle::HasWindowHandle::window_handle(window)
            .map_err(|error| error.to_string())?;
        #[cfg(target_os = "linux")]
        gtk::init().map_err(|error| error.to_string())?;
        let (goes, opens) = (self.signal.clone(), self.signal.clone());
        let loads = self.signal.clone();
        let builder = wry::WebViewBuilder::new()
            .with_incognito(true)
            .with_devtools(false)
            .with_clipboard(false)
            .with_general_autofill_enabled(false)
            // Whoever writes in the conversation goes on writing there.
            .with_focused(false)
            .with_permission_handler(|_| wry::PermissionResponse::Deny)
            .with_download_started_handler(|_, _| false)
            .with_navigation_handler(move |url| match visit(&url) {
                Visit::Here => true,
                Visit::Outside(link) => {
                    let _ = goes.try_send(News::Outside(link));
                    false
                }
                Visit::Refused => false,
            })
            .with_new_window_req_handler(move |url, _| {
                match visit(&url) {
                    // One pane, one page: it opens in place.
                    Visit::Here => {
                        let _ = opens.try_send(News::Here(url));
                    }
                    Visit::Outside(link) => {
                        let _ = opens.try_send(News::Outside(link));
                    }
                    Visit::Refused => {}
                }
                wry::NewWindowResponse::Deny
            })
            .with_on_page_load_handler(move |event, url| {
                let _ = loads.try_send(match event {
                    wry::PageLoadEvent::Started => News::Loading,
                    wry::PageLoadEvent::Finished => News::Loaded(url),
                });
            })
            .with_background_color(design::WEB_PAGE_BACKGROUND)
            .with_visible(self.visible)
            .with_url(self.address.url());
        #[cfg(target_os = "macos")]
        let builder = {
            use wry::WebViewBuilderExtDarwin as _;
            let crashed = self.signal.clone();
            builder
                .with_allow_link_preview(false)
                .with_on_web_content_process_terminate_handler(move || {
                    let _ = crashed.try_send(News::Crashed);
                })
        };
        Page::open(builder, window, placement)
    }
}

impl Render for LivePage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = design::tokens(cx);
        let page = cx.weak_entity();
        let area = div()
            .id("live-page")
            .test_support()
            .relative()
            .h_full()
            .w_full()
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            .children(self.problem.map(|problem| {
                div()
                    .id("live-page-problem")
                    .test_support()
                    .p(t.space.large)
                    .whitespace_normal()
                    .sovra_text(TextRole::Body, cx)
                    .child(problem)
            }))
            .child(
                canvas(
                    move |bounds, window, cx| {
                        let _ = page.update(cx, |page, cx| page.place(bounds, window, cx));
                    },
                    |_, (), _, _| {},
                )
                .absolute()
                .size_full(),
            );
        let area = match self.width.pixels() {
            Some(width) => area.max_w(width),
            None => area,
        };
        div()
            .flex()
            .justify_center()
            .size_full()
            .min_w_0()
            .min_h_0()
            .child(area)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::{AppContext as _, Entity, TestAppContext, size};

    /// A test's window can hold no web page, so the browser's news is given by hand.
    fn page(cx: &mut TestAppContext) -> Entity<LivePage> {
        let address = PageAddress::parse("http://localhost:5173/").expect("an address");
        cx.new(|cx| LivePage::new(address, PageWidth::Full, cx))
    }

    fn outside(url: &str) -> News {
        match visit(url) {
            Visit::Outside(link) => News::Outside(link),
            other => panic!("{url} is elsewhere, not {other:?}"),
        }
    }

    #[gpui_kit::test]
    fn reload_says_so_until_it_is_done(cx: &mut TestAppContext) {
        let page = page(cx);
        page.update(cx, |page, cx| {
            assert_eq!(page.status(), "Opening…");
            page.hear(News::Loaded("http://localhost:5173/shop".into()), cx);
            assert_eq!(page.status(), "");
            assert_eq!(page.url(), "http://localhost:5173/shop");
            page.reload(cx);
            assert_eq!(page.status(), "Reloading…");
            page.hear(News::Loading, cx);
            assert_eq!(page.status(), "Reloading…");
            page.hear(News::Loaded("http://localhost:5173/shop".into()), cx);
            assert_eq!(page.status(), "Reloaded");
        });
        cx.executor().advance_clock(SAID * 2);
        cx.run_until_parked();
        page.read_with(cx, |page, _| assert_eq!(page.status(), ""));
    }

    #[gpui_kit::test]
    fn a_page_cannot_change_the_question_under_the_pointer(cx: &mut TestAppContext) {
        let page = page(cx);
        page.update(cx, |page, cx| {
            page.hear(outside("https://example.com/a"), cx);
            page.hear(outside("https://example.org/b"), cx);
            assert_eq!(page.outside().expect("a question").site, "example.com");
            let answered = page.take_outside(cx).expect("the link");
            assert_eq!(answered.url, "https://example.com/a");
            assert!(page.outside().is_none());
        });
    }

    /// The heading and **Open in browser** never name another computer, whatever the
    /// browser reports.
    #[gpui_kit::test]
    fn an_address_elsewhere_is_never_the_heading(cx: &mut TestAppContext) {
        let page = page(cx);
        page.update(cx, |page, cx| {
            page.hear(News::Loaded("https://example.com/".into()), cx);
            assert_eq!(page.heading(), "localhost:5173");
            assert_eq!(page.url(), "http://localhost:5173/");
        });
    }

    #[gpui_kit::test]
    fn a_window_that_holds_no_page_says_what_to_do(cx: &mut TestAppContext) {
        let (client, _commands, _events) = sovra_runtime::Client::loopback();
        cx.update(|cx| crate::init(client, cx));
        let address = PageAddress::parse("http://localhost:5173/").expect("an address");
        let window = cx.open_window(size(gpui_kit::px(400.), gpui_kit::px(300.)), |_, cx| {
            LivePage::new(address, PageWidth::Full, cx)
        });
        cx.run_until_parked();
        window
            .read_with(cx, |page, _| {
                assert!(page.browser.is_none());
                assert!(
                    page.problem
                        .is_some_and(|text| text.contains("Open in browser"))
                );
            })
            .expect("the window is open");
    }
}

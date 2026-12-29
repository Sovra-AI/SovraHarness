//! Puts a web page inside Sovra's window, at an exact device-pixel place. What the
//! page may do is its owner's: a plugin's page and a running project's have policies
//! of their own, and share nothing but this.
//!
//! macOS and Windows use Wry's own child views. On Linux Wry only accepts an Xlib
//! window handle while GPUI gives an XCB one, so the page could not open at all.
//! Both name the same X11 window, so GTK makes the page's window here and moves it
//! inside Sovra's by that number.

use std::ops::Deref;

use gpui_kit::Window;

use super::Placement;

pub(crate) struct Page {
    // Dropped before the window that contains it.
    view: wry::WebView,
    #[cfg(target_os = "linux")]
    frame: linux::Frame,
}

impl Deref for Page {
    type Target = wry::WebView;

    fn deref(&self) -> &wry::WebView {
        &self.view
    }
}

/// Lets GTK handle what is waiting for its pages. Call it every frame while a page is
/// open. Bounded, so an untrusted page cannot monopolize GPUI's event loop by
/// scheduling more GTK callbacks.
#[cfg(target_os = "linux")]
pub(crate) fn pump() {
    for _ in 0..8 {
        if !gtk::events_pending() {
            break;
        }
        gtk::main_iteration_do(false);
    }
}

#[cfg(not(target_os = "linux"))]
impl Page {
    pub(crate) fn open(
        builder: wry::WebViewBuilder<'_>,
        window: &Window,
        place: Placement,
    ) -> Result<Self, String> {
        let view = builder
            .with_bounds(place.rect())
            .build_as_child(window)
            .map_err(|error| error.to_string())?;
        Ok(Self { view })
    }

    pub(crate) fn place(&self, place: Placement, _scale: f32) -> Result<(), String> {
        self.view
            .set_bounds(place.rect())
            .map_err(|error| error.to_string())
    }

    pub(crate) fn show(&self, visible: bool) -> Result<(), String> {
        self.view
            .set_visible(visible)
            .map_err(|error| error.to_string())
    }
}

#[cfg(target_os = "linux")]
impl Page {
    pub(crate) fn open(
        builder: wry::WebViewBuilder<'_>,
        window: &Window,
        place: Placement,
    ) -> Result<Self, String> {
        use wry::WebViewBuilderExtUnix as _;
        let frame = linux::Frame::inside(window, place)?;
        let view = builder
            .build_gtk(frame.contents())
            .map_err(|error| error.to_string())?;
        Ok(Self { view, frame })
    }

    pub(crate) fn place(&self, place: Placement, scale: f32) -> Result<(), String> {
        self.frame.place(place);
        // WebKitGTK draws one CSS pixel per GTK pixel and knows no fractional
        // scale, so the page is zoomed by whatever GTK does not cover.
        self.view
            .zoom(f64::from(scale) / f64::from(self.frame.scale()))
            .map_err(|error| error.to_string())
    }

    /// Drop-down lists are GTK's own windows, so they need Sovra's look separately.
    pub(super) fn style_lists(&self, window: &Window, cx: &gpui_kit::App) {
        self.frame.style(&crate::design::browser_lists(
            window,
            self.frame.scale(),
            cx,
        ));
    }

    pub(crate) fn show(&self, visible: bool) -> Result<(), String> {
        self.view
            .set_visible(visible)
            .map_err(|error| error.to_string())?;
        self.frame.show(visible);
        Ok(())
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use std::{cell::Cell, time::Duration};

    use gtk::{gdk, glib, prelude::*};
    use wry::raw_window_handle::{HasWindowHandle, RawWindowHandle};

    use super::{Placement, Window};

    /// A GTK window that lives inside Sovra's own window.
    pub(super) struct Frame {
        window: gtk::Window,
        contents: gtk::Box,
        style: gtk::CssProvider,
        size: Cell<(u32, u32)>,
    }

    /// Long enough for Sovra to have drawn the frame the page was moved in.
    const FRAME_DRAWN: Duration = Duration::from_millis(100);

    impl Frame {
        pub(super) fn inside(parent: &Window, place: Placement) -> Result<Self, String> {
            let handle =
                HasWindowHandle::window_handle(parent).map_err(|error| error.to_string())?;
            let id = match handle.as_raw() {
                RawWindowHandle::Xcb(handle) => handle.window.get().into(),
                RawWindowHandle::Xlib(handle) => handle.window,
                _ => return Err("Sovra's window is not an X11 window".into()),
            };
            let display = gdk::Display::default()
                .and_then(|display| display.downcast::<gdkx11::X11Display>().ok())
                .ok_or("GTK is not using the X11 display")?;
            let parent = gdkx11::X11Window::foreign_new_for_display(&display, id);

            // A popup is never framed, moved or focused away by the window manager.
            let window = gtk::Window::new(gtk::WindowType::Popup);
            let contents = gtk::Box::new(gtk::Orientation::Vertical, 0);
            window.add(&contents);
            window.realize();
            let style = gtk::CssProvider::new();
            if let Some(screen) = gdk::Screen::default() {
                gtk::StyleContext::add_provider_for_screen(
                    &screen,
                    &style,
                    gtk::STYLE_PROVIDER_PRIORITY_USER,
                );
            }
            let frame = Self {
                window,
                contents,
                style,
                size: Cell::default(),
            };
            frame
                .window
                .window()
                .ok_or("GTK could not make the page's window")?
                .reparent(parent.upcast_ref(), place.x, place.y);
            frame.place(place);
            Ok(frame)
        }

        pub(super) fn contents(&self) -> &gtk::Box {
            &self.contents
        }

        pub(super) fn style(&self, css: &str) {
            if let Err(error) = self.style.load_from_data(css.as_bytes()) {
                tracing::warn!(%error, "plugin page lists kept the desktop's style");
            }
        }

        /// How many device pixels GTK draws per pixel of its own: a whole number.
        pub(super) fn scale(&self) -> i32 {
            self.window.scale_factor().max(1)
        }

        pub(super) fn place(&self, place: Placement) {
            let scale = self.scale();
            let size = |pixels: u32| i32::try_from(pixels).unwrap_or(i32::MAX) / scale;
            self.window.move_(place.x / scale, place.y / scale);
            self.window
                .resize(size(place.width).max(1), size(place.height).max(1));
            if self.size.replace((place.width, place.height)) == (place.width, place.height) {
                // A page of a new size draws itself again. One that only moved does not,
                // and the frame Sovra is drawing meanwhile covers the part of its new
                // place that was not under it before.
                self.window.queue_draw();
                let page = self.window.downgrade();
                glib::timeout_add_local_once(FRAME_DRAWN, move || {
                    if let Some(page) = page.upgrade() {
                        page.queue_draw();
                    }
                });
            }
        }

        pub(super) fn show(&self, visible: bool) {
            if visible {
                self.window.show_all();
            } else {
                self.window.hide();
            }
            self.window.display().flush();
        }
    }

    impl Drop for Frame {
        fn drop(&mut self) {
            // Closing finishes on GTK's next turn; the page must be gone now.
            self.show(false);
            self.window.close();
            if let Some(screen) = gdk::Screen::default() {
                gtk::StyleContext::remove_provider_for_screen(&screen, &self.style);
            }
        }
    }
}

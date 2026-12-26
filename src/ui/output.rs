//! An output: a full-screen window on a display, showing only the picture
//! of the source routed to it, black around a picture of another shape.

use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::prelude::*;
use gpui::{AnyWindowHandle, App, Bounds, Context, DisplayId, Entity, MouseButton, ObjectFit, RenderImage, Subscription, Task, WeakEntity, Window, WindowBounds, WindowHandle, WindowKind, WindowOptions, div, img, rgb};

use super::station::Station;

pub struct OutputView {
    station: WeakEntity<Station>,
    uuid: String,
    main: AnyWindowHandle,
    /// The image last drawn here: each window uploads its own copy, freed
    /// when the picture changes.
    shown: Option<Arc<RenderImage>>,
    /// A callback for the display's next refresh is waiting.
    awaiting: bool,
    /// When the display last refreshed, as far as this window has heard.
    refreshed: Instant,
    _observe: Subscription,
    _fallback: Task<()>,
}

/// How long without a refresh before the window looks for pictures on its
/// own (hidden, or on a platform that stops asking for frames).
const REFRESH_SILENCE: Duration = Duration::from_millis(50);

/// Open the output full screen on `display` (stable id `uuid`).
pub fn open(display: DisplayId, uuid: String, station: &Entity<Station>, main: AnyWindowHandle, cx: &mut App) -> anyhow::Result<WindowHandle<OutputView>> {
    let options = WindowOptions {
        // macOS: a plain window on the display, then `cover_screen`.
        // Elsewhere the system's full screen.
        window_bounds: Some(if cfg!(target_os = "macos") {
            WindowBounds::Windowed(cx.find_display(display).map_or_else(|| Bounds::maximized(Some(display), cx), |d| d.bounds()))
        } else {
            WindowBounds::Fullscreen(Bounds::maximized(Some(display), cx))
        }),
        display_id: Some(display),
        titlebar: None,
        // The controls keep the keyboard.
        focus: false,
        show: true,
        kind: WindowKind::Normal,
        is_movable: false,
        is_minimizable: false,
        app_id: Some("airsplice-display".into()),
        ..Default::default()
    };
    cx.open_window(options, |window, cx| {
        // Not in tests: GPUI's test windows have no native window and
        // panic when asked for one.
        #[cfg(all(target_os = "macos", not(test)))]
        if let Some(view) = native_view(window) {
            // Not now: AppKit answers a change of frame or style by calling
            // back into GPUI at once, which cannot be let in while a window
            // is being opened ("RefCell already borrowed"). After this
            // turn, and only if the window is still there.
            let handle = window.window_handle();
            cx.spawn(async move |cx| {
                if handle.update(cx, |_, _, _| ()).is_ok() {
                    cover_screen(view);
                }
            })
            .detach();
        }
        #[cfg(not(all(target_os = "macos", not(test))))]
        let _ = window;
        cx.new(|cx| {
            // Pictures are looked for at each refresh of the display; this
            // is for when none comes.
            let fallback = cx.spawn_in(window, async move |this, cx| {
                loop {
                    cx.background_executor().timer(Duration::from_millis(16)).await;
                    if this.update(cx, |this: &mut OutputView, cx| this.catch_up(cx)).is_err() {
                        return;
                    }
                }
            });
            OutputView {
                station: station.downgrade(),
                uuid,
                main,
                shown: None,
                awaiting: false,
                refreshed: Instant::now(),
                // A route changed shows as a different picture; the station
                // changing otherwise (a preview, a menu) is not this window's
                // business.
                _observe: cx.observe(station, |this: &mut OutputView, _, cx| this.poll(cx)),
                _fallback: fallback,
            }
        })
    })
}

/// macOS: over the whole screen, menu bar included, as show software does.
/// GPUI makes even a window without a title bar "titled" (it draws its own),
/// and macOS keeps a titled window's frame below the menu bar whatever its
/// level, so the window is made borderless (keeping the full-size content
/// GPUI expects), put above the menu bar's level and on every Space, and
/// given the screen's whole frame. A borderless window cannot take the
/// keyboard, which the controls keep anyway.
#[cfg(all(target_os = "macos", not(test)))]
fn cover_screen(view: usize) {
    use objc2::msg_send;
    use objc2::runtime::AnyObject;
    use objc2_core_foundation::CGRect;
    // NSMainMenuWindowLevel, and the Space behaviours: on every Space,
    // staying put, out of Cmd-` cycling, beside full-screen apps.
    const ABOVE_MENU_BAR: isize = 24 + 1;
    const BEHAVIOUR: usize = (1 << 0) | (1 << 4) | (1 << 6) | (1 << 8);
    // NSWindowStyleMaskBorderless (0) with NSWindowStyleMaskFullSizeContentView.
    const BORDERLESS: usize = 1 << 15;
    unsafe {
        let view = view as *mut AnyObject;
        let ns_window: *mut AnyObject = msg_send![view, window];
        if ns_window.is_null() {
            return;
        }
        let screen: *mut AnyObject = msg_send![ns_window, screen];
        if screen.is_null() {
            return;
        }
        let frame: CGRect = msg_send![screen, frame];
        let _: () = msg_send![ns_window, setStyleMask: BORDERLESS];
        let _: () = msg_send![ns_window, setLevel: ABOVE_MENU_BAR];
        let _: () = msg_send![ns_window, setCollectionBehavior: BEHAVIOUR];
        let _: () = msg_send![ns_window, setFrame: frame, display: true];
    }
}

/// The window's native view, as a number so it can be kept for later. It
/// is only good on the main thread, and while the window is open.
#[cfg(all(target_os = "macos", not(test)))]
fn native_view(window: &Window) -> Option<usize> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let handle = HasWindowHandle::window_handle(window).ok()?;
    let RawWindowHandle::AppKit(h) = handle.as_raw() else { return None };
    Some(h.ns_view.as_ptr() as usize)
}

impl OutputView {
    /// The picture it shows now, if any.
    pub fn shown(&self) -> Option<&Arc<RenderImage>> {
        self.shown.as_ref()
    }
}

impl OutputView {
    /// Redraw if the source has a newer picture than the one shown, or none
    /// where there was one. A window with nothing new is not redrawn.
    fn poll(&mut self, cx: &mut Context<Self>) {
        let newest = self.station.upgrade().and_then(|s| s.read(cx).newest_for(&self.uuid));
        let same = match (&self.shown, &newest) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        if !same {
            cx.notify();
        }
    }

    /// Called often: looks for a picture if the display has not refreshed
    /// lately to do it.
    fn catch_up(&mut self, cx: &mut Context<Self>) {
        if self.refreshed.elapsed() >= REFRESH_SILENCE {
            self.poll(cx);
        }
    }

    /// Ask to be told of the display's next refresh, once. The picture taken
    /// then is drawn straight after, so sources of 50 or 60 pictures a second
    /// are shown at the display's pace, not a timer's.
    fn await_refresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.awaiting {
            return;
        }
        self.awaiting = true;
        let this = cx.weak_entity();
        window.on_next_frame(move |window, cx| {
            let _ = this.update(cx, |this, cx| {
                this.awaiting = false;
                this.refreshed = Instant::now();
                this.poll(cx);
                this.await_refresh(window, cx);
            });
        });
    }
}

impl Render for OutputView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let picture = self.station.upgrade().and_then(|s| s.read(cx).newest_for(&self.uuid));
        if let Some(old) = self.shown.take()
            && !picture.as_ref().is_some_and(|p| Arc::ptr_eq(p, &old))
        {
            let _ = window.drop_image(old);
        }
        self.shown = picture.clone();
        self.await_refresh(window, cx);
        let main = self.main;
        div()
            .id("output")
            .size_full()
            .bg(rgb(0x000000))
            // A click here (someone reaching for the controls) hands the
            // keyboard back to them.
            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                let _ = main.update(cx, |_, window, _| window.activate_window());
            })
            .children(picture.map(|p| img(p).size_full().object_fit(ObjectFit::Contain)))
    }
}

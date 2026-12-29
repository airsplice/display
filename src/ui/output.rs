//! An output: a full-screen window on a display, showing only the picture
//! of the source routed to it, placed as the display's adjustment has it,
//! black around it.

use std::time::{Duration, Instant};

use gpui::prelude::*;
use gpui::{AnyWindowHandle, App, Bounds, Context, DisplayId, Entity, MouseButton, Subscription, Task, WeakEntity, Window, WindowBounds, WindowHandle, WindowKind, WindowOptions, div, rgb};

use super::picture;
use super::station::Station;
use crate::adjust::Adjust;
use crate::source::Picture;

pub struct OutputView {
    station: WeakEntity<Station>,
    uuid: String,
    main: AnyWindowHandle,
    /// The picture last drawn here. Each window uploads its own copy of an
    /// image, freed when the picture changes.
    shown: Option<Picture>,
    /// How it was placed when last drawn.
    placed: Adjust,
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
        // macOS: a plain window on the display, then `cover_when_open`.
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
        #[cfg(not(test))]
        airsplice_ui::screen::cover_when_open(window, cx);
        #[cfg(test)]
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
                placed: Adjust::default(),
                awaiting: false,
                refreshed: Instant::now(),
                // A route changed shows as a different picture; the station
                // changing otherwise (a preview, a menu) is not this window's
                // business. The station passes on the engine's changes.
                _observe: cx.observe(station, |this: &mut OutputView, _, cx| this.poll(cx)),
                _fallback: fallback,
            }
        })
    })
}

impl OutputView {
    /// The picture it shows now, if any.
    pub fn shown(&self) -> Option<&Picture> {
        self.shown.as_ref()
    }
}

impl OutputView {
    /// How it is placed now.
    pub fn placed(&self) -> &Adjust {
        &self.placed
    }

    /// Redraw if the source has a newer picture than the one shown, or none
    /// where there was one, or the picture is to be placed differently. A
    /// window with nothing new is not redrawn.
    fn poll(&mut self, cx: &mut Context<Self>) {
        let Some(station) = self.station.upgrade() else { return };
        let engine = station.read(cx).engine.read(cx);
        let newest = engine.newest_for(&self.uuid);
        let same = match (&self.shown, &newest) {
            (Some(a), Some(b)) => a.ptr_eq(b),
            (None, None) => true,
            _ => false,
        };
        if !same || engine.adjust(&self.uuid) != self.placed {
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
        let station = self.station.upgrade();
        let picture = station.as_ref().and_then(|s| s.read(cx).engine.read(cx).newest_for(&self.uuid));
        self.placed = station.map(|s| s.read(cx).engine.read(cx).adjust(&self.uuid)).unwrap_or_default();
        if let Some(old) = self.shown.take()
            && !picture.as_ref().is_some_and(|p| p.ptr_eq(&old))
        {
            picture::release(old, window);
        }
        self.shown = picture.clone();
        self.await_refresh(window, cx);
        let main = self.main;
        div()
            .id("output")
            .size_full()
            .overflow_hidden()
            .bg(rgb(0x000000))
            // A click here (someone reaching for the controls) hands the
            // keyboard back to them.
            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                let _ = main.update(cx, |_, window, _| window.activate_window());
            })
            .children(picture.as_ref().map(|p| picture::element(p, &self.placed)))
    }
}

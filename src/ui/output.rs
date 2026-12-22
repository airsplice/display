//! An output: a full-screen window on a display, showing only the picture
//! of the source routed to it, black around a picture of another shape.

use std::sync::Arc;

use gpui::prelude::*;
use gpui::{AnyWindowHandle, App, Bounds, Context, DisplayId, Entity, MouseButton, ObjectFit, RenderImage, Subscription, WeakEntity, Window, WindowBounds, WindowHandle, WindowKind, WindowOptions, div, img, rgb};

use super::station::Station;

pub struct OutputView {
    station: WeakEntity<Station>,
    uuid: String,
    main: AnyWindowHandle,
    /// The image last drawn here: each window uploads its own copy, freed
    /// when the picture changes.
    shown: Option<Arc<RenderImage>>,
    _observe: Subscription,
}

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
        cover_screen(window);
        #[cfg(not(all(target_os = "macos", not(test))))]
        let _ = window;
        cx.new(|cx| OutputView { station: station.downgrade(), uuid, main, shown: None, _observe: cx.observe(station, |_, _, cx| cx.notify()) })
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
fn cover_screen(window: &Window) {
    use objc2::msg_send;
    use objc2::runtime::AnyObject;
    use objc2_core_foundation::CGRect;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    // NSMainMenuWindowLevel, and the Space behaviours: on every Space,
    // staying put, out of Cmd-` cycling, beside full-screen apps.
    const ABOVE_MENU_BAR: isize = 24 + 1;
    const BEHAVIOUR: usize = (1 << 0) | (1 << 4) | (1 << 6) | (1 << 8);
    // NSWindowStyleMaskBorderless (0) with NSWindowStyleMaskFullSizeContentView.
    const BORDERLESS: usize = 1 << 15;
    let Ok(handle) = HasWindowHandle::window_handle(window) else { return };
    let RawWindowHandle::AppKit(h) = handle.as_raw() else { return };
    unsafe {
        let view = h.ns_view.as_ptr() as *mut AnyObject;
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

impl OutputView {
    /// The picture it shows now, if any.
    pub fn shown(&self) -> Option<&Arc<RenderImage>> {
        self.shown.as_ref()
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

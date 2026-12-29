use gpui::{App, Application, Bounds, Menu, MenuItem, TitlebarOptions, WindowBounds, WindowOptions, point, prelude::*, px, size};
use airsplice_display::session::Kept;
use airsplice_display::source::Catalog;
use airsplice_display::ui::icons::Assets;
use airsplice_display::ui::station::{self, OpenShow, Quit, SaveShow, SaveShowAs, Station, ToggleOutputs};

/// What people see the app called.
const TITLE: &str = "Airsplice Display";

/// The Dock icon when run outside an app bundle, as with `cargo run`; a
/// bundle has its own.
#[cfg(target_os = "macos")]
fn dock_icon() {
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};
    const ICON: &[u8] = include_bytes!("../assets/icon.png");
    // SAFETY: AppKit and Foundation calls on the main thread, with the
    // types they take; the image lives as long as the app.
    unsafe {
        let bundle: *mut AnyObject = msg_send![class!(NSBundle), mainBundle];
        let id: *mut AnyObject = msg_send![bundle, bundleIdentifier];
        if !id.is_null() {
            return;
        }
        let data: *mut AnyObject = msg_send![class!(NSData), dataWithBytes: ICON.as_ptr().cast::<std::ffi::c_void>(), length: ICON.len()];
        let image: *mut AnyObject = msg_send![class!(NSImage), alloc];
        let image: *mut AnyObject = msg_send![image, initWithData: data];
        if image.is_null() {
            return;
        }
        let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
        let _: () = msg_send![app, setApplicationIconImage: image];
    }
}

fn main() {
    airsplice_memory::return_large_blocks();
    airsplice_omt::limit_workers();
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).init();
    Application::new().with_assets(Assets).run(move |cx: &mut App| {
        #[cfg(target_os = "macos")]
        dock_icon();
        station::bind_keys(cx);
        cx.on_action(|_: &Quit, cx| cx.quit());
        cx.set_menus(vec![
            Menu { name: TITLE.into(), items: vec![MenuItem::action("Quit", Quit)] },
            Menu {
                name: "File".into(),
                items: vec![MenuItem::action("Open…", OpenShow), MenuItem::action("Save", SaveShow), MenuItem::action("Save As…", SaveShowAs)],
            },
            Menu { name: "View".into(), items: vec![MenuItem::action("Outputs On or Off", ToggleOutputs)] },
        ]);
        let bounds = Bounds::centered(None, size(px(1200.), px(760.)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some(TITLE.into()),
                    // macOS draws the traffic lights over our own title bar,
                    // Elsewhere the system title bar is kept.
                    appears_transparent: cfg!(target_os = "macos"),
                    traffic_light_position: Some(point(px(12.), px(12.))),
                }),
                window_min_size: Some(size(px(860.), px(520.))),
                app_id: Some("airsplice-display".into()),
                focus: true,
                ..Default::default()
            },
            |window, cx| {
                cx.new(|cx| {
                    let mut s = Station::new(Catalog::start(), Kept::default_location(), window, cx);
                    s.enable_sound(cx);
                    s
                })
            },
        )
        .expect("failed to open the main window");
        // Closing the controls quits; output windows close with them.
        cx.on_window_closed(|cx| {
            if !cx.windows().iter().any(|w| w.downcast::<Station>().is_some()) {
                cx.quit();
            }
        })
        .detach();
        cx.activate(true);
    });
}
